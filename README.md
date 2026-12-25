# relais

[Version française](README.fr.md)

A webhook delivery service that survives power cuts. Programs hand it events over HTTP, and it delivers them to other services, signed, in order, again and again until they are taken. Once it has answered yes to an event, neither a killed process nor a plug pulled out of the wall makes it forget.

**[Open the page](https://imtoocompedidiv.github.io/relais/)**, in English or in French, to see it happen. The program runs there one step at a time, with its memory, the cache of the system and the disk side by side. You pull the plug when you like, choose which sectors the disk had time to save, plug it back in and follow the recovery. You can also break the program in one of seventeen ways and let the simulator find the shortest story in which it breaks a promise.

![The machine is unplugged and dark. Its memory and its cache are empty. On the disk, one order is half written: some of its sectors were saved, others were not.](docs/cut-en.png)

A *relais* is an electrical relay, and also the inn where mail coaches changed horses.

## What it promises

- **At least once.** An event that has its receipt is delivered at least once, or waits among the dead letters if its destination refuses it too often or stays silent for three days. From there an operator can send it again.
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
| Simulated lives, all promises checked at every step | 1,000,000 lives, with 2,765,567 power cuts, 3,123,948 killed processes and 1,909,095 disk errors. No broken promise. | `lab lives --count 1000000` |
| Twelve small lives, unplugged at each step in every possible way | 20,182 power cuts. No broken promise. | `cargo test --release --package simulator every_power_cut` |
| Mistakes added on purpose, one at a time | 19 out of 19 caught, in each of 20 searches. | `lab faults --campaigns 20` |
| The real program, killed with SIGKILL while it works | 3,000 kills, 597,039 events accepted. None lost, none out of order. | `lab kill --kills 3000` |
| The real program on ext4, its disk frozen and copied to cut the power | 150 cuts, 180,273 events accepted. None lost, none out of order. | `lab plug --cuts 150` |

Figures of the [campaign of 25 December 2026](https://github.com/Imtoocompedidiv/relais/actions/runs/51791172616), on machines of GitHub Actions, at commit `80ca0c6`. The simulator lives 13,000 lives per second on the four threads of one of these machines.
<!-- end of checks -->

The last two rows are worth comparing. A version of the program that never calls `fsync` survives hundreds of SIGKILLs, because the system still holds what the dead process had written. At the first power cuts, it loses events or whole files of its log. The CI checks both facts on every push, so that a green run means something. These power cuts freeze the virtual disk of an ext4 file system, copy it and start again from the copy. They lose what the system had in memory. What the cache of a drive could lose on its own is left to the simulator.

### Mistakes added on purpose

A simulator that never finds anything proves nothing. The engine can be compiled with nineteen mistakes that a program of this kind can make, turned on one at a time. A search lives one life after another until a promise breaks, then removes from that life everything that can be removed. The released program contains none of this code.

<!-- faults -->
| Mistake | Lives needed, median | at worst | Steps of the shortest life |
| --- | --: | --: | --: |
| It never calls fsync. | 5 | 25 | 9 |
| It gives the receipt before fsync has ended. | 88 | 226 | 12 |
| It saves a new file, and forgets to save its name in the directory. | 20 | 79 | 21 |
| It moves on to a new file without saving the end of the previous one. | 67 | 451 | 14 |
| It tries again after an fsync that failed, and believes the second answer. | 47 | 256 | 11 |
| After a restart, it trusts what it reads without writing it again. | 60 | 396 | 12 |
| It does not verify the checksum of what it reads. | 43 | 369 | 6 |
| It writes after an unfinished record without cutting it. | 8 | 34 | 13 |
| It cuts damaged data as if it were an unfinished write. | 20 | 123 | 15 |
| It takes an unfinished write for damage, and refuses to start. | 4 | 34 | 6 |
| It delivers an event before saving it. | 6 | 31 | 13 |
| It marks an event as delivered as soon as it leaves. | 1 | 2 | 4 |
| It credits a late answer to the event being delivered now. | 28 | 94 | 12 |
| It answers a repeated request at once, before the first one is saved. | 1 | 5 | 3 |
| It forgets the idempotency keys when it restarts. | 3 | 21 | 15 |
| It removes an old file before the copies of its events are saved. | 358 | 1,060 | 71 |
| It drops the dead letters when it cleans the log. | 46 | 226 | 56 |
| After a restart, it gives again the numbers of forgotten events. | 12,159 | 82,335 | 69 |
| It delivers the next event before the death of the previous one is saved. | 45 | 218 | 15 |
<!-- end of faults -->

These mistakes were chosen by the author of the engine, who may have overlooked the same things twice.

### From outside

`tests/service.test.mjs` speaks to the real program through another implementation of HTTP and TLS, and checks its signatures with the official Standard Webhooks library. `tests/log.mjs` reads the log with nothing but the [description of its format](docs/format.md). `tests/page.test.mjs` runs the page in Chromium, Firefox and WebKit, at 1440 and 390 pixels wide, with the mouse and with the keyboard, and looks for accessibility defects with axe.

## Speed

Each event is on the disk before its producer has its receipt.

<!-- speed -->
| Connections | Events accepted per second | Half of them within | 99% of them within |
| --: | --: | --: | --: |
| 1 | 3,069 | 0.30 ms | 0.58 ms |
| 8 | 12,219 | 0.62 ms | 1.23 ms |
| 64 | 40,708 | 1.53 ms | 3.42 ms |
| 256 | 51,144 | 4.90 ms | 7.45 ms |

Bodies of 200 bytes, on a GitHub Actions machine whose disk completes 3,581 fsyncs per second. Events that arrive during an fsync share the next one.
<!-- end of speed -->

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

The program contains [rustls](https://github.com/rustls/rustls) (Apache-2.0, ISC or MIT) with [aws-lc-rs](https://github.com/aws/aws-lc-rs) (ISC, over AWS-LC, whose parts are under ISC, Apache-2.0, BSD-3-Clause and MIT), and the certificate authorities of Mozilla through [webpki-roots](https://github.com/rustls/webpki-roots) (CDLA-Permissive-2.0). The page is set in [B612](https://github.com/polarsys/b612) (SIL Open Font License 1.1), a typeface made for the cockpits of Airbus. The tests use [Playwright](https://github.com/microsoft/playwright) (Apache-2.0), [axe-core](https://github.com/dequelabs/axe-core) (MPL-2.0) and the [Standard Webhooks library](https://github.com/standard-webhooks/standard-webhooks) (MIT).

The rest is under the [MIT licence](LICENSE).
