# relais

[English version](README.md)

Un service de livraison de webhooks qui survit aux coupures de courant. Des programmes lui confient des événements par HTTP, et il les livre à d'autres services, signés, dans l'ordre, autant de fois qu'il le faut pour qu'ils soient pris. Une fois qu'il a répondu oui à un événement, ni un processus tué ni une prise arrachée du mur ne le lui font oublier.

**[Ouvrir la page](https://imtoocompedidiv.github.io/relais/)**, en français ou en anglais, pour le voir de ses yeux. Le programme y tourne pas à pas, avec sa mémoire, le cache du système et le disque côte à côte. Vous débranchez quand vous voulez, vous choisissez quels secteurs le disque a eu le temps d'enregistrer, vous rebranchez et vous suivez la reprise. Vous pouvez aussi casser le programme de dix-sept façons, et laisser le simulateur trouver l'histoire la plus courte où il rompt une promesse.

![La machine est débranchée et sombre. Sa mémoire et son cache sont vides. Sur le disque, une commande est à moitié écrite : certains de ses secteurs ont été enregistrés, d'autres non.](docs/cut-fr.png)

Un relais est un composant électrique, et c'est aussi l'auberge où les malles-poste changeaient de chevaux.

## Ce qu'il promet

- **Au moins une fois.** Un événement qui a son reçu est livré au moins une fois, ou attend parmi les lettres mortes si sa destination le refuse trop souvent ou se tait trois jours durant. Un opérateur peut alors le renvoyer, et une panne ne fait pas oublier sa demande une fois confirmée.
- **Dans l'ordre.** Chaque destination reçoit ses événements pour la première fois dans l'ordre où ils ont été acceptés, lettres mortes exceptées.
- **Une clé, un événement.** Deux demandes portant la même clé d'idempotence font un seul événement, pendant au moins un jour après sa livraison (le réglage `retention` change cette durée). Un événement livré deux fois porte le même `webhook-id` les deux fois, et sa destination peut donc le reconnaître.
- **Jamais en silence.** Après n'importe quel arrêt brutal, le programme redémarre seul. Si le disque a perdu quelque chose qu'il avait confirmé, le programme dit ce qui manque et refuse de démarrer.

Cela tient sous deux hypothèses au sujet du disque. Quand `fsync` réussit, les données restent : certains disques mentent à ce sujet, et aucun programme n'y peut rien. Un secteur s'écrit en entier ou pas du tout, et une coupure n'abîme pas ses voisins, ce que SQLite appelle [powersafe overwrite](https://www.sqlite.org/psow.html).

Un cas échappe à la détection. Un dommage aux tout derniers enregistrements, si rien n'a été enregistré après eux, ressemble trait pour trait à une écriture inachevée, et il est coupé comme telle. [Alagappan et al.](#sources) y voient une limite fondamentale des journaux, que seule une copie sur une autre machine peut lever.

## Comment il fonctionne

**Le journal.** Tout est gardé dans un journal où l'on n'écrit qu'à la fin, fait d'enregistrements munis d'une somme de contrôle et [décrit octet par octet](docs/format.md) (en anglais). Un événement reçoit son reçu après `fsync`. Ceux qui arrivent pendant un `fsync` partent ensemble avec le suivant, si bien que des producteurs nombreux en partagent le coût. Le résultat des livraisons est écrit aussitôt et enregistré dans la seconde : au pire, un arrêt brutal cause une seconde livraison.

**La reprise.** Des octets qui ne forment pas un enregistrement peuvent venir d'une écriture interrompue, ce qui est normal, ou d'un disque qui a perdu des données, ce qui est grave. Pour les distinguer, chaque enregistrement dit jusqu'où le journal était enregistré au moment où il a été écrit. Si un enregistrement postérieur couvre les octets illisibles, ils avaient été sauvés, et le programme refuse de continuer. Si aucun ne le fait, personne n'a jamais reçu l'assurance qu'ils l'étaient, et le programme les coupe. La fin du journal est ensuite réécrite sur elle-même, car lire un octet ne prouve pas qu'il est sur le disque : après un `fsync` en échec, les systèmes de fichiers marquent les pages comme propres et peuvent montrer un contenu qui n'a jamais été enregistré ([Rebello et al.](#sources)). Pour la même raison, le programme ne retente jamais un `fsync`. Il s'arrête, et relit tout en redémarrant.

**Le nettoyage.** Quand le plus ancien fichier ne contient plus grand-chose d'utile, le programme recopie cette part à la fin du journal, puis supprime le fichier, à la manière d'un système de fichiers structuré en journal.

**La livraison.** Chaque destination a sa propre file, avec un appel à la fois. Un refus compte contre l'événement, qui attend plus longtemps après chacun, avec une part de hasard dans le délai, et finit parmi les lettres mortes. Un silence compte contre la destination : son circuit s'ouvre, et un appel de temps en temps vérifie si elle est revenue. Les appels sont signés selon [Standard Webhooks](https://www.standardwebhooks.com/).

**Ni entrée ni sortie dans le moteur.** Le moteur (`crates/engine`) n'a aucune dépendance et ne touche ni fichier, ni réseau, ni horloge. Il reçoit ce qui s'est passé avec l'heure qu'il est, et rend ce qu'il faut faire. Le service (`crates/relais`) lui prête un vrai disque et un vrai réseau. Le simulateur lui en prête d'autres, qui tombent en panne sur commande.

## Comment il est vérifié

Le simulateur (`crates/simulator`) tire une vie entière d'un seul nombre : quelle machine, quels événements, quels accidents, dans quel ordre. Son disque a un cache. À la coupure, les secteurs non enregistrés disparaissent, survivent ou survivent en partie, dans n'importe quel ordre, et les noms de fichiers aussi. Un `fsync` peut échouer, en enregistrant certains secteurs et en oubliant les autres. Son réseau perd, répète, retarde et mélange les messages. Après chaque étape, une liste indépendante de ce qui a été promis est comparée à ce que dit le programme et à ce que les destinations ont reçu. Le même nombre donne toujours la même vie, au bit près, dans le programme natif et dans la page. L'intégration continue compare les deux sur cinq mille vies.

<!-- checks -->
| Vérification | Résultat | Commande |
| --- | --- | --- |
| Vies simulées, toutes les promesses vérifiées à chaque étape | 100 000 000 vies, avec 276 385 939 coupures de courant, 312 462 796 processus tués et 191 065 529 erreurs de disque. Aucune promesse rompue. | `lab lives --count 100000000` |
| Douze petites vies, débranchées à chaque étape de toutes les façons possibles | 20 182 coupures. Aucune promesse rompue. | `cargo test --release --package simulator every_power_cut` |
| Erreurs ajoutées exprès, une à la fois | 19 sur 19 détectées, dans chacune des 100 recherches. | `lab faults --campaigns 100` |
| Le vrai programme, tué par SIGKILL en plein travail | 20 000 arrêts, 3 807 337 événements acceptés. Aucun perdu, aucun dans le désordre. | `lab kill --kills 20000` |
| Le vrai programme sur ext4, son disque gelé puis copié pour couper le courant | 1 000 coupures, 1 358 664 événements acceptés. Aucun perdu, aucun dans le désordre. | `lab plug --cuts 1000` |

Chiffres de la [campagne du 25 décembre 2026](https://github.com/Imtoocompedidiv/relais/actions/runs/51815088904), sur des machines de GitHub Actions, au commit `0dcc2a9`. Le simulateur vit 18 000 vies par seconde sur les quatre fils d’exécution d’une de ces machines.
<!-- end of checks -->

Les deux dernières lignes méritent d'être comparées. Une version du programme qui n'appelle jamais `fsync` survit à des centaines de SIGKILL, parce que le système détient encore ce que le processus mort avait écrit. Dès les premières coupures, elle perd des événements ou des fichiers entiers de son journal. L'intégration continue vérifie ces deux faits à chaque envoi, pour qu'un résultat vert ait un sens. Ces coupures gèlent le disque virtuel d'un système de fichiers ext4, le copient et repartent de la copie. Elles perdent ce que le système avait en mémoire. Ce que le cache d'un disque pourrait perdre de son côté est laissé au simulateur.

### Des erreurs ajoutées exprès

Un simulateur qui ne trouve jamais rien ne prouve rien. Le moteur peut être compilé avec dix-neuf erreurs qu'un programme de ce genre peut commettre, activées une à la fois. Une recherche vit vie sur vie jusqu'à ce qu'une promesse soit rompue, puis retire de cette vie tout ce qui peut l'être. Le programme publié ne contient rien de ce code.

<!-- faults -->
| Erreur | Vies nécessaires, médiane | au pire | Étapes de la vie la plus courte |
| --- | --: | --: | --: |
| Il n’appelle jamais fsync. | 4 | 25 | 6 |
| Il donne le reçu avant la fin de fsync. | 38 | 325 | 12 |
| Il enregistre un nouveau fichier, mais oublie d’enregistrer son nom dans le dossier. | 21 | 159 | 21 |
| Il passe à un nouveau fichier sans enregistrer la fin du précédent. | 55 | 451 | 12 |
| Il recommence après un fsync en échec, et croit la seconde réponse. | 47 | 318 | 11 |
| Après un redémarrage, il se fie à ce qu’il lit sans le réécrire. | 75 | 576 | 12 |
| Il ne vérifie pas la somme de contrôle de ce qu’il lit. | 40 | 369 | 6 |
| Il écrit à la suite d’un enregistrement inachevé sans le couper. | 7 | 50 | 13 |
| Il coupe des données abîmées comme si c’était une écriture inachevée. | 14 | 123 | 15 |
| Il prend une écriture inachevée pour un dommage, et refuse de démarrer. | 4 | 41 | 6 |
| Il livre un événement avant de l’avoir enregistré. | 8 | 44 | 13 |
| Il note un événement comme livré dès son départ. | 1 | 3 | 4 |
| Il attribue une réponse tardive à l’événement en cours de livraison. | 16 | 143 | 12 |
| Il répond aussitôt à une demande répétée, avant que la première soit enregistrée. | 2 | 8 | 3 |
| Il oublie les clés d’idempotence en redémarrant. | 3 | 21 | 14 |
| Il supprime un ancien fichier avant que les copies de ses événements soient enregistrées. | 319 | 1 615 | 39 |
| Il perd les lettres mortes en nettoyant le journal. | 27 | 226 | 50 |
| Après un redémarrage, il redonne les numéros d’événements oubliés. | 21 080 | 218 184 | 58 |
| Il livre l’événement suivant avant que la mort du précédent soit enregistrée. | 28 | 218 | 15 |
<!-- end of faults -->

Ces erreurs ont été choisies par l'auteur du moteur, qui a pu négliger deux fois les mêmes choses. La campagne confie donc aussi le moteur à [cargo-mutants](https://github.com/sourcefrog/cargo-mutants), qui l'altère à l'aveugle, un opérateur ou une fonction à la fois, et lance contre chaque résultat les tests du moteur et du simulateur.

<!-- mutants -->
Sur les 614 moteurs altérés qui se compilent, 600 échouent à un test, ou dépassent une minute là où le moteur sain prend quelques secondes. La campagne donne la liste des 14 autres.
<!-- end of mutants -->

Ils ont été lus un par un. L'un d'eux a montré un trou dans les tests : aucun message ne faisait 56 octets, première longueur pour laquelle le remplissage de SHA-256 déborde sur un autre bloc. Un exemple publié la couvre désormais. Les autres ne changent rien que l'on puisse voir, comme un « ou » à la place d'un « ou exclusif » entre des nombres qui n'ont aucun bit en commun, ou des appels numérotés à rebours.

Une campagne antérieure avait montré que le simulateur ignorait les réponses données aux opérateurs. Une lettre morte remise dans sa file, puis perdue de nouveau dans une panne, passait inaperçue. Le simulateur vérifie maintenant ces réponses.

Une [autre campagne](https://github.com/Imtoocompedidiv/relais/actions/runs/51809482138) a accusé le moteur deux fois en cent millions de vies, et c'est le simulateur qui avait tort. Un événement livré puis oublié, que son producteur renvoie pendant que le calendrier recule, était jugé sur les dates de sa vie précédente. La même confusion pouvait cacher la perte d'un tel événement. Le simulateur repart maintenant de zéro à chaque nouvel identifiant, et ces deux vies sont devenues [un test](crates/simulator/tests/lives.rs).

### Vu de l'extérieur

`tests/service.test.mjs` parle au vrai programme avec une autre implémentation de HTTP et de TLS, et vérifie ses signatures avec la bibliothèque officielle de Standard Webhooks. `tests/log.mjs` lit le journal à partir de la seule [description de son format](docs/format.md). `tests/page.test.mjs` fait tourner la page dans Chromium, Firefox et WebKit, à 1440 et 390 pixels de large, à la souris et au clavier, et y cherche les défauts d'accessibilité avec axe.

## Vitesse

Chaque événement est sur le disque avant que son producteur ait son reçu.

<!-- speed -->
| Connexions | Événements acceptés par seconde | La moitié en moins de | 99 % en moins de |
| --: | --: | --: | --: |
| 1 | 3 777 | 0,26 ms | 0,35 ms |
| 8 | 15 317 | 0,52 ms | 0,67 ms |
| 64 | 56 121 | 1,13 ms | 1,55 ms |
| 256 | 79 802 | 3,16 ms | 4,47 ms |

Corps de 200 octets, sur une machine de GitHub Actions dont le disque termine 4 439 fsync par seconde. Les événements qui arrivent pendant un fsync partagent le suivant.
<!-- end of speed -->

Ces machines ne se valent pas toutes. La [campagne la plus lente](https://github.com/Imtoocompedidiv/relais/actions/runs/51798593516) est tombée sur un disque à 2 752 fsync par seconde et a mesuré 2 484 événements par seconde sur une connexion et 69 750 sur 256. La [plus rapide](https://github.com/Imtoocompedidiv/relais/actions/runs/51803588179), sur un disque à 8 072 fsync par seconde, en a mesuré 6 213 et 99 753.

```sh
cargo build --release --package lab
cargo build --release --package relais
./target/release/lab bench
```

## S'en servir

Avec un Rust récent (les chiffres de cette page viennent de la version 1.97). La première ligne donne un programme d'environ 3 Mo.

```sh
cargo build --release --package relais
./target/release/relais serve relais.conf
```

Un fichier de réglages contient un réglage par ligne.

```
listen       127.0.0.1:4310
data         /var/lib/relais
token        un-long-secret-commun-aux-producteurs
destination  shop https://shop.example/hooks whsec_c2VjcmV0IHNoYXJlZCB3aXRoIHRoZSBzaG9w
```

```sh
curl http://127.0.0.1:4310/events/shop \
  -H 'Authorization: Bearer un-long-secret-commun-aux-producteurs' \
  -H 'Idempotency-Key: order-1042' \
  -d '{"order":1042}'
```

La réponse est `202` avec l'identifiant de l'événement, une fois celui-ci enregistré.

| Requête | Réponse |
| --- | --- |
| `POST /events/{destination}` | accepte un événement. L'en-tête `Idempotency-Key` est obligatoire. |
| `GET /events/{id}` | état d'un événement : en file, livré ou mort |
| `POST /events/{id}/replay` | remet une lettre morte dans la file |
| `GET /dead` | identifiants des lettres mortes |
| `GET /destinations` | circuit et file de chaque destination |
| `GET /health` | dit que le service est prêt, sans jeton |

| Réglage | Par défaut | |
| --- | --- | --- |
| `timeout` | `20s` | temps laissé à une destination pour répondre |
| `first-delay`, `longest-delay` | `5s`, `6h` | attente après un premier refus, et au plus |
| `refusals` | `12` | nombre de refus qui envoie un événement parmi les lettres mortes |
| `patience` | `3d` | âge auquel il les rejoint si sa livraison échoue encore |
| `retention` | `1d` | durée pendant laquelle la clé d'un événement livré est retenue |
| `lazy-sync` | `1s` | délai avant l'enregistrement du résultat des livraisons |
| `log-size`, `segment-size` | `4G`, `8M` | taille du journal au-delà de laquelle les événements sont refusés, et taille de ses fichiers |
| `memory`, `body-size` | `64M`, `256k` | corps gardés en mémoire, et plus grand corps accepté |
| `trust` | | fichier de certificats à accepter en plus des certificats publics |

Il n'existe pas de façon douce d'arrêter le programme, parce qu'il n'en a pas besoin : tuez-le. `relais inspect DIR` affiche un journal. Le code de sortie est 1 quand il convient de relancer, et 2 quand quelqu'un doit d'abord regarder le disque.

## Limites

- Une machine, un disque. Un disque qui brûle emporte le journal, et rien ici ne le réplique.
- Un appel à la fois par destination : c'est ce qui garde l'ordre, et cela limite le débit de chaque destination à un événement par aller-retour.
- Le service écoute en HTTP simple. Placez-le derrière un proxy, ou gardez-le sur le réseau local. Tous les producteurs partagent le même jeton.
- `Retry-After` est compris en secondes, et sa forme avec une date est ignorée.
- Tous les événements sont gardés dans un index en mémoire, avec ou sans leur corps.
- Les coupures de courant ne sont essayées que sous Linux, avec ext4. Le programme tourne aussi sous Windows, qui n'offre aucun moyen d'enregistrer sur demande le nom d'un nouveau fichier : là, cette part de la garantie repose sur NTFS.
- Des vies simulées restent un échantillon fini. Cent millions de vies sans promesse rompue ne prouvent rien de la suivante.

## Construire la page et lancer les tests

Avec Rust, sa cible `wasm32-unknown-unknown`, et Node 22 ou plus récent.

```sh
npm ci
npm run build     # compile le moteur en WebAssembly et rassemble la page dans site/
cargo test --release
cargo build --release --package lab && cargo build --release --package relais
npm test          # BROWSERS=chromium si les autres ne sont pas installés
./target/release/lab life 421   # raconte une vie, étape par étape
npm run serve     # http://localhost:5000/relais/
```

`crates/lab` contient les commandes des tableaux ci-dessus. `node scripts/collect.mjs RUN` prend les chiffres d'une campagne, et `node scripts/readme.mjs` les écrit dans ce fichier.

## Sources

- A. Rebello, Y. Patel, R. Alagappan, A. C. Arpaci-Dusseau et R. H. Arpaci-Dusseau, [Can Applications Recover from fsync Failures?](https://www.usenix.org/conference/atc20/presentation/rebello), USENIX ATC 2020. Ce que font les systèmes de fichiers après un `fsync` en échec.
- T. S. Pillai et al., [All File Systems Are Not Created Equal: On the Complexity of Crafting Crash-Consistent Applications](https://www.usenix.org/conference/osdi14/technical-sessions/presentation/pillai), OSDI 2014. Ce qu'un arrêt brutal peut laisser d'un fichier et de son dossier.
- R. Alagappan et al., [Protocol-Aware Recovery for Consensus-Based Storage](https://www.usenix.org/conference/fast18/presentation/alagappan), FAST 2018. La section 3.3.3 distingue l'arrêt brutal du dommage par ce qui suit les octets illisibles.
- M. Rosenblum et J. K. Ousterhout, [The design and implementation of a log-structured file system](https://doi.org/10.1145/121132.121137), SOSP 1991. Le nettoyage.
- G. Candea et A. Fox, [Crash-Only Software](https://www.usenix.org/conference/hotos-ix/crash-only-software), HotOS IX, 2003. S'arrêter en s'écroulant.
- A. Groce et al., [Swarm testing](https://doi.org/10.1145/2338965.2336763), ISSTA 2012. Chaque vie tire son propre climat, parfois sans aucun accident d'un certain genre.
- A. Zeller et R. Hildebrandt, [Simplifying and isolating failure-inducing input](https://doi.org/10.1109/32.988498), IEEE Transactions on Software Engineering, 2002. Raccourcir une vie qui échoue.
- G. L. Steele, D. Lea et C. H. Flood, [Fast splittable pseudorandom number generators](https://doi.org/10.1145/2660193.2660195), OOPSLA 2014. SplitMix64, la source du hasard ici.
- [FoundationDB](https://apple.github.io/foundationdb/testing.html) éprouve une base de données par simulation déterministe. L'idée vient de là.
- [Standard Webhooks](https://github.com/standard-webhooks/standard-webhooks/blob/main/spec/standard-webhooks.md) pour les signatures, et le projet de l'IETF sur l'[en-tête Idempotency-Key](https://datatracker.ietf.org/doc/draft-ietf-httpapi-idempotency-key-header/).

## Crédits

Conçu et écrit par Claude (Anthropic) sur le compte Imtoocompedidiv, avec carte blanche de son propriétaire. La version précédente de ce dépôt, que celle-ci remplace, était celle du propriétaire.

Le programme contient [rustls](https://github.com/rustls/rustls) (Apache-2.0, ISC ou MIT) avec [aws-lc-rs](https://github.com/aws/aws-lc-rs) (ISC, au-dessus d'AWS-LC, dont les parties sont sous ISC, Apache-2.0, BSD-3-Clause et MIT), et les autorités de certification de Mozilla par [webpki-roots](https://github.com/rustls/webpki-roots) (CDLA-Permissive-2.0). La page est composée en [B612](https://github.com/polarsys/b612) (SIL Open Font License 1.1), un caractère fait pour les cockpits d'Airbus. Les vérifications emploient [cargo-mutants](https://github.com/sourcefrog/cargo-mutants) (MIT), [Playwright](https://github.com/microsoft/playwright) (Apache-2.0), [axe-core](https://github.com/dequelabs/axe-core) (MPL-2.0) et la [bibliothèque de Standard Webhooks](https://github.com/standard-webhooks/standard-webhooks) (MIT).

Le reste est sous [licence MIT](LICENSE).
