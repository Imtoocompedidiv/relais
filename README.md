# relais

[Version française](README.fr.md)

A webhook delivery service that survives power cuts. Programs hand it events over HTTP, and it delivers them to other services, signed, in order, again and again until they are taken. Once it has answered yes to an event, neither a killed process nor a plug pulled out of the wall makes it forget.

**[Open the page](https://imtoocompedidiv.github.io/relais/)**, in English or in French, to see it happen. The program runs there one step at a time, with its memory, the cache of the system and the disk side by side. You pull the plug when you like, choose which sectors the disk had time to save, plug it back in and follow the recovery. You can also break the program in one of seventeen ways and let the simulator find the shortest story in which it breaks a promise.

![The machine is unplugged and dark. Its memory and its cache are empty. On the disk, one order is half written: some of its sectors were saved, others were not.](docs/cut-en.png)

A *relais* is an electrical relay, and also the inn where mail coaches changed horses.

## What it promises

- **At least once.** An event that has its receipt is delivered at least once, or waits among the dead letters if its destination refuses it too often or stays silent for three days. From there an operator can send it again, and a crash does not make the service forget this request once it is confirmed.
- **In order.** Each destination receives its events for the first time in the order in which they were accepted, dead letters excepted.
- **One key, one event.** Two requests with the same idempotency key make one event, for at least a day after its delivery (`retention` changes this). If an event is delivered twice, it bears the same `webhook-id` both times, so its destination can tell.
- **Never silently.** After any crash the program starts again on its own. If the disk has lost something that it had confirmed, the program says what is missing and refuses to start.

This holds under two assumptions about the disk. When `fsync` succeeds, the data stays: some drives lie about it, and no program can do anything about that. A sector is written whole or not at all, and a power cut does not damage its neighbours, which SQLite calls [powersafe overwrite](https://www.sqlite.org/psow.html).

One case escapes detection. Damage to the very last records, when nothing was saved after them, looks exactly like an unfinished write, and is cut as such. [Alagappan et al.](#sources) call it a fundamental limitation of logs, which only a copy on another machine can lift.

## How it works

**The log.** Everything lives in an append-only log of checksummed records, [described byte by byte](docs/format.md). An event gets its receipt after `fsync`. Events that arrive while an `fsync` is running leave together with the next one, so that many producers share the cost. Outcomes of deliveries are written at once and synced within a second: at worst, a crash causes a second delivery.

**Recovery.** Bytes that are not a record may come from an interrupted write, which is normal, or from a disk that has lost data, which is serious. To tell them apart, each record says up to where the log had been synced when it was written. If a later record covers the unreadable bytes, they had been saved, and the program refuses to go on. If none does, nobody was ever told that they were safe, and the program cuts them. The end of the log is then written again over itself, because reading a byte does not prove that it is on the disk: after a failed `fsync`, file systems mark the pages as clean and may show content that was never saved ([Rebello et al.](#sources)). For the same reason, the program never retries an `fsync`. It stops, and reads everything again when it starts.

**Cleaning.** When the oldest file holds little that is still useful, the program copies that part to the end of the log, then removes the file, as a log-structured file system does.

**Delivery.** Each destination has its own queue, with one call at a time. A refusal counts against the event, which waits longer after each one, with some chance in the delay, and ends up among the dead letters. Silence counts against the destination: its circuit opens, and one call from time to time checks whether it is back. Calls are signed according to [Standard Webhooks](https://www.standardwebhooks.com/).

**No input or output in the engine.** The engine (`crates/engine`) has no dependency and touches neither file, network nor clock. It receives what happened along with the time, and returns what must be done. The service (`crates/relais`) lends it a real disk and a real network. The simulator lends it others, which fail on demand.

## How it is checked

The simulator (`crates/simulator`) lives a whole life from a single number: which machine, which events, which accidents, in what order. Its disk has a cache. On a power cut, unsaved sectors vanish, survive or survive in part, in any order, and so do the names of files. An `fsync` may fail, saving some of the sectors and forgetting the others. Its network loses, repeats, delays and reorders messages. After each step, an independent list of what has been promised is compared with what the program says and with what destinations have received. The same number always gives the same life, to the bit, in the native program and in the page. The CI compares both on five thousand lives.

<!-- checks -->
| Check | Result | Command |
| --- | --- | --- |
| Simulated lives, all promises checked at every step | 100,000,000 lives, with 276,385,939 power cuts, 312,462,796 killed processes and 191,065,529 disk errors. No broken promise. | `lab lives --count 100000000` |
| Twelve small lives, unplugged at each step in every possible way | 20,182 power cuts. No broken promise. | `cargo test --release --package simulator every_power_cut` |
| Mistakes added on purpose, one at a time | 19 out of 19 caught, in each of 100 searches. | `lab faults --campaigns 100` |
| The real program, killed with SIGKILL while it works | 20,000 kills, 3,807,337 events accepted. None lost, none out of order. | `lab kill --kills 20000` |
| The real program on ext4, its disk frozen and copied to cut the power | 1,000 cuts, 1,358,664 events accepted. None lost, none out of order. | `lab plug --cuts 1000` |

Figures of the [campaign of 25 December 2026](https://github.com/Imtoocompedidiv/relais/actions/runs/51815088904), on machines of GitHub Actions, at commit `0dcc2a9`. The simulator lives 18,000 lives per second on the four threads of one of these machines.
<!-- end of checks -->

The last two rows are worth comparing. A version of the program that never calls `fsync` survives hundreds of SIGKILLs, because the system still holds what the dead process had written. At the first power cuts, it loses events or whole files of its log. The CI checks both facts on every push, so that a green run means something. These power cuts freeze the virtual disk of an ext4 file system, copy it and start again from the copy. They lose what the system had in memory. What the cache of a drive could lose on its own is left to the simulator.

### Mistakes added on purpose

A simulator that never finds anything proves nothing. The engine can be compiled with nineteen mistakes that a program of this kind can make, turned on one at a time. A search lives one life after another until a promise breaks, then removes from that life everything that can be removed. The released program contains none of this code.

<!-- faults -->
| Mistake | Lives needed, median | at worst | Steps of the shortest life |
| --- | --: | --: | --: |
| It never calls fsync. | 4 | 25 | 6 |
| It gives the receipt before fsync has ended. | 38 | 325 | 12 |
| It saves a new file, and forgets to save its name in the directory. | 21 | 159 | 21 |
| It moves on to a new file without saving the end of the previous one. | 55 | 451 | 12 |
| It tries again after an fsync that failed, and believes the second answer. | 47 | 318 | 11 |
| After a restart, it trusts what it reads without writing it again. | 75 | 576 | 12 |
| It does not verify the checksum of what it reads. | 40 | 369 | 6 |
| It writes after an unfinished record without cutting it. | 7 | 50 | 13 |
| It cuts damaged data as if it were an unfinished write. | 14 | 123 | 15 |
| It takes an unfinished write for damage, and refuses to start. | 4 | 41 | 6 |
| It delivers an event before saving it. | 8 | 44 | 13 |
| It marks an event as delivered as soon as it leaves. | 1 | 3 | 4 |
| It credits a late answer to the event being delivered now. | 16 | 143 | 12 |
| It answers a repeated request at once, before the first one is saved. | 2 | 8 | 3 |
| It forgets the idempotency keys when it restarts. | 3 | 21 | 14 |
| It removes an old file before the copies of its events are saved. | 319 | 1,615 | 39 |
| It drops the dead letters when it cleans the log. | 27 | 226 | 50 |
| After a restart, it gives again the numbers of forgotten events. | 21,080 | 218,184 | 58 |
| It delivers the next event before the death of the previous one is saved. | 28 | 218 | 15 |
<!-- end of faults -->

These mistakes were chosen by the author of the engine, who may have overlooked the same things twice. So the campaign also hands the engine to [cargo-mutants](https://github.com/sourcefrog/cargo-mutants), which alters it blindly, one operator or one function at a time, and runs the tests of the engine and of the simulator against each result.

<!-- mutants -->
Of the 614 altered engines that compile, 600 fail a test, or exceed a minute where the sound engine takes a few seconds. The campaign lists the other 14.
<!-- end of mutants -->

They were read one by one. One of them showed a hole in the tests: no message had 56 bytes, the first length for which the padding of SHA-256 spills into another block. A published example covers it now. The others change nothing that anybody could see, such as an "or" in place of an "exclusive or" between numbers that have no bit in common, or calls numbered downwards.

An earlier campaign had shown that the simulator ignored the answers given to operators. A dead letter put back in its queue, then lost again in a crash, went unnoticed. The simulator checks these answers now.

[Another campaign](https://github.com/Imtoocompedidiv/relais/actions/runs/51809482138) accused the engine twice in a hundred million lives, and the simulator was the one at fault. An event delivered, then forgotten, that its producer sends again while the calendar goes back was judged on the dates of its former life. The same confusion could hide the loss of such an event. The simulator now starts from nothing at each new identifier, and those two lives have become [a test](crates/simulator/tests/lives.rs).

### From outside

`tests/service.test.mjs` speaks to the real program through another implementation of HTTP and TLS, and checks its signatures with the official Standard Webhooks library. `tests/log.mjs` reads the log with nothing but the [description of its format](docs/format.md). `tests/page.test.mjs` runs the page in Chromium, Firefox and WebKit, at 1440 and 390 pixels wide, with the mouse and with the keyboard, and looks for accessibility defects with axe.

## Speed

Each event is on the disk before its producer has its receipt.

<!-- speed -->
| Connections | Events accepted per second | Half of them within | 99% of them within |
| --: | --: | --: | --: |
| 1 | 3,777 | 0.26 ms | 0.35 ms |
| 8 | 15,317 | 0.52 ms | 0.67 ms |
| 64 | 56,121 | 1.13 ms | 1.55 ms |
| 256 | 79,802 | 3.16 ms | 4.47 ms |

Bodies of 200 bytes, on a GitHub Actions machine whose disk completes 4,439 fsyncs per second. Events that arrive during an fsync share the next one.
<!-- end of speed -->

These machines are not all alike. [The slowest campaign](https://github.com/Imtoocompedidiv/relais/actions/runs/51798593516) fell on a disk with 2,752 fsyncs per second and measured 2,484 events per second on one connection and 69,750 on 256. [The fastest](https://github.com/Imtoocompedidiv/relais/actions/runs/51803588179), on a disk with 8,072 fsyncs per second, measured 6,213 and 99,753.

```sh
cargo build --release --package lab
cargo build --release --package relais
./target/release/lab bench
```

## Run it

With a recent Rust (the figures of this page come from 1.97). The first line gives a program of about 3 MB.

```sh
cargo build --release --package relais
./target/release/relais serve relais.conf
```

A settings file has one setting per line.

```
listen       127.0.0.1:4310
data         /var/lib/relais
token        a-long-secret-shared-with-producers
destination  shop https://shop.example/hooks whsec_c2VjcmV0IHNoYXJlZCB3aXRoIHRoZSBzaG9w
```

```sh
curl http://127.0.0.1:4310/events/shop \
  -H 'Authorization: Bearer a-long-secret-shared-with-producers' \
  -H 'Idempotency-Key: order-1042' \
  -d '{"order":1042}'
```

The answer is `202` with the identifier of the event, once it is saved.

| Request | Answer |
| --- | --- |
| `POST /events/{destination}` | accepts an event. The `Idempotency-Key` header is required. |
| `GET /events/{id}` | state of an event: queued, delivered or dead |
| `POST /events/{id}/replay` | puts a dead letter back in the queue |
| `GET /dead` | identifiers of the dead letters |
| `GET /destinations` | circuit and queue of each destination |
| `GET /health` | says that the service is ready, without a token |

| Setting | Default | |
| --- | --- | --- |
| `timeout` | `20s` | time that a destination has to answer |
| `first-delay`, `longest-delay` | `5s`, `6h` | wait after a first refusal, and at most |
| `refusals` | `12` | refusals before an event joins the dead letters |
| `patience` | `3d` | age at which it joins them if its delivery still fails |
| `retention` | `1d` | time during which the key of a delivered event is remembered |
| `lazy-sync` | `1s` | delay before outcomes of deliveries are synced |
| `log-size`, `segment-size` | `4G`, `8M` | size of the log beyond which events are refused, and of its files |
| `memory`, `body-size` | `64M`, `256k` | bodies kept in memory, and largest body |
| `trust` | | file of certificates to trust besides the public ones |

There is no way to stop the program gently, because it does not need one: kill it. `relais inspect DIR` prints a log. The exit status is 1 when starting again is the right thing to do, and 2 when somebody must look at the disk first.

## Limits

- One machine, one disk. A disk that burns takes the log with it, and nothing here replicates.
- One call at a time per destination: this keeps the order, and bounds the rate of each destination to one event per round trip.
- The service listens in plain HTTP. Put it behind a proxy, or keep it on the local network. Every producer shares the same token.
- `Retry-After` is understood in seconds, and its form with a date is ignored.
- All events are kept in an index in memory, with or without their bodies.
- Power cuts are tried on Linux with ext4 only. The program also runs on Windows, which offers no way to save the name of a new file on request: there, that part of the guarantee rests on NTFS.
- Simulated lives are a finite sample. A hundred million lives without a broken promise prove nothing about the next one.

## Build the page and run the tests

With Rust, its `wasm32-unknown-unknown` target, and Node 22 or later.

```sh
npm ci
npm run build     # compiles the engine to WebAssembly and gathers the page in site/
cargo test --release
cargo build --release --package lab && cargo build --release --package relais
npm test          # BROWSERS=chromium if the others are not installed
./target/release/lab life 421   # tells one life, step by step
npm run serve     # http://localhost:5000/relais/
```

`crates/lab` holds the commands of the tables above. `node scripts/collect.mjs RUN` takes the figures of a campaign, and `node scripts/readme.mjs` writes them in this file.

## Sources

- A. Rebello, Y. Patel, R. Alagappan, A. C. Arpaci-Dusseau and R. H. Arpaci-Dusseau, [Can Applications Recover from fsync Failures?](https://www.usenix.org/conference/atc20/presentation/rebello), USENIX ATC 2020. What file systems do after an `fsync` that failed.
- T. S. Pillai et al., [All File Systems Are Not Created Equal: On the Complexity of Crafting Crash-Consistent Applications](https://www.usenix.org/conference/osdi14/technical-sessions/presentation/pillai), OSDI 2014. What a crash may leave of a file and of its directory.
- R. Alagappan et al., [Protocol-Aware Recovery for Consensus-Based Storage](https://www.usenix.org/conference/fast18/presentation/alagappan), FAST 2018. Section 3.3.3 tells a crash from corruption in a log by what follows the unreadable bytes.
- M. Rosenblum and J. K. Ousterhout, [The design and implementation of a log-structured file system](https://doi.org/10.1145/121132.121137), SOSP 1991. Cleaning.
- G. Candea and A. Fox, [Crash-Only Software](https://www.usenix.org/conference/hotos-ix/crash-only-software), HotOS IX, 2003. Stopping by crashing.
- A. Groce et al., [Swarm testing](https://doi.org/10.1145/2338965.2336763), ISSTA 2012. Each life draws its own weather, some without a given kind of accident.
- A. Zeller and R. Hildebrandt, [Simplifying and isolating failure-inducing input](https://doi.org/10.1109/32.988498), IEEE Transactions on Software Engineering, 2002. Shortening a failing life.
- G. L. Steele, D. Lea and C. H. Flood, [Fast splittable pseudorandom number generators](https://doi.org/10.1145/2660193.2660195), OOPSLA 2014. SplitMix64, the source of chance here.
- [FoundationDB](https://apple.github.io/foundationdb/testing.html) tests a database by deterministic simulation. The idea comes from there.
- [Standard Webhooks](https://github.com/standard-webhooks/standard-webhooks/blob/main/spec/standard-webhooks.md) for signatures, and the IETF draft of the [Idempotency-Key header](https://datatracker.ietf.org/doc/draft-ietf-httpapi-idempotency-key-header/).

## Credits

Designed and written by Claude (Anthropic) on the Imtoocompedidiv account, with carte blanche from its owner. The earlier version of this repository, which this one replaces, was the owner's.

The program contains [rustls](https://github.com/rustls/rustls) (Apache-2.0, ISC or MIT) with [aws-lc-rs](https://github.com/aws/aws-lc-rs) (ISC, over AWS-LC, whose parts are under ISC, Apache-2.0, BSD-3-Clause and MIT), and the certificate authorities of Mozilla through [webpki-roots](https://github.com/rustls/webpki-roots) (CDLA-Permissive-2.0). The page is set in [B612](https://github.com/polarsys/b612) (SIL Open Font License 1.1), a typeface made for the cockpits of Airbus. The checks use [cargo-mutants](https://github.com/sourcefrog/cargo-mutants) (MIT), [Playwright](https://github.com/microsoft/playwright) (Apache-2.0), [axe-core](https://github.com/dequelabs/axe-core) (MPL-2.0) and the [Standard Webhooks library](https://github.com/standard-webhooks/standard-webhooks) (MIT).

The rest is under the [MIT licence](LICENSE).
