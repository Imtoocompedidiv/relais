// Tells what has just happened, from the facts reported by the simulator.
// `before` and `now` are two consecutive states of the same life.

const sound = (records) => (records === 1 ? 'one record is sound' : `${records} records are sound`);
const intact = (records) => (records === 1 ? 'un enregistrement est intact' : `${records} enregistrements sont intacts`);

const say = {
  en: {
    begin: 'The program is ready. Its log holds two records: the header of the file, and a mark that says it has started.',
    sent: (e, shop, place) => `${shop} sends order ${e}, for the ${place.toLowerCase()}.`,
    sentAgain: (e, shop) => `${shop} has no receipt for ${e}, and sends it again.`,
    closed: (e, shop) => `The program does not answer. ${shop} will send ${e} again.`,
    lost: (e) => `A message about ${e} is lost on the network.`,
    submitted: (e) => `The program receives ${e}. Before it answers, it asks the disk to write the order down and to save it.`,
    known: (e) => `The program knows ${e} already: same key, same event, same receipt.`,
    knownEarly: (e) => `The program knows ${e} already, but it is not saved yet. This request will wait too.`,
    queued: (e) => `The program receives ${e}. The disk is busy: ${e} will be part of its next write.`,
    write: (size) => `The disk has taken ${size} bytes. They are in its cache, in memory: a power cut now would erase them.`,
    sync: 'fsync has ended: what was in the cache is on the disk.',
    syncNothing: 'fsync has ended. There was nothing left to save.',
    syncLies: 'This fsync says that all is well. Yet the disk still lacks what the first one could not save.',
    accepted: (e) => `${e} is saved, so the program sends the receipt.`,
    writtenOnly: (e) => `${e} is written, and the program already sends the receipt.`,
    create: 'The file is full. The program starts another one.',
    createFirst: 'The program creates its file again.',
    names: 'The names of the files are saved too.',
    namesNew: 'The name of the new file is saved too: a power cut would no longer make it disappear.',
    truncate: 'The unfinished end of the log is cut.',
    remove: 'The oldest file is no longer useful. The program removes it.',
    boot: 'The program starts. It knows nothing of what came before, and will learn it from its log.',
    list: 'The program looks at which files exist.',
    body: 'The program reads an event back from its log.',
    cleaning: 'The program reads its oldest file again, to copy at the end of the log what is still useful.',
    read: (file, records) => `The program reads file ${file}: ${sound(records)}.`,
    readCut: (file, records, bytes) =>
      `The program reads file ${file}: ${sound(records)}, then come ${bytes} bytes that are not a whole record. No later record says that they had been saved, so this is an interrupted write. The program will cut it.`,
    readDamage: (file, records) =>
      `The program reads file ${file}: ${sound(records)}, then come damaged bytes. A later record says that they had been saved, and the program pays no attention to it: it will cut everything.`,
    unopened: 'The last file was only being created. The program starts it again.',
    startMark: 'The program notes in its log that it has started.',
    rewrite: 'The program writes the end of the log again, over itself. Having read these bytes does not prove that they are on the disk.',
    ready: (list) => `The program is ready again.${list}`,
    recovered: (list) => ` Here is what it learned from its log: ${list}.`,
    status: { queued: (e) => `${e} remains to be delivered`, delivered: (e) => `${e} is delivered`, dead: (e) => `${e} is a dead letter` },
    holds: (e, shop) => `${shop} has the receipt for ${e}. From now on, Relais answers for it.`,
    called: (e, place) => `The program calls the ${place.toLowerCase()} to deliver ${e}.`,
    taken: (e, place) => `The ${place.toLowerCase()} takes ${e}.`,
    takenAgain: (e, place) => `The ${place.toLowerCase()} receives ${e} once more, with the same identifier. It can tell that it already has it.`,
    refused: (e, place) => `The ${place.toLowerCase()} refuses ${e}.`,
    unreachable: (place) => `The ${place.toLowerCase()} does not answer.`,
    overloaded: (place) => `The ${place.toLowerCase()} is overloaded, and asks for time.`,
    heard: (e) => `The program learns that ${e} is delivered. It writes it down without waiting for fsync: at worst, ${e} will be delivered twice.`,
    heardBad: (e) => `${e} is not delivered. The program will try again later.`,
    tooLate: (e) => `This answer about ${e} comes too late: the program no longer waits for it.`,
    gaveUp: (e) => `No answer about ${e} within the time limit. The program will call again.`,
    buried: (e) => `${e} has been refused too many times. It joins the dead letters, and the next events can leave.`,
    replay: 'An operator puts the dead letter back in the queue.',
    elapse: 'Time passes.',
    killed: 'The process is killed. Its memory is gone, but the system still holds what it had written.',
    cut: 'The power goes. Memory and cache are empty: only the disk remains.',
    partial: 'In grey, what is left of an interrupted write.',
    nothingLost: 'Nothing was waiting in the cache, so nothing is missing.',
    gone: (e) => `${e} is lost. Its shop has no receipt, so nothing was promised: it will send it again.`,
    goneHeld: (e) => `${e} is not on the disk, though its receipt had left.`,
    safe: (list) => (list.length > 1 ? `${list.join(', ')} are on the disk.` : `${list[0]} is on the disk.`),
    unanswered: (e) => `${e} is on the disk, though its shop has heard nothing yet.`,
    rot: 'One bit has decayed on the disk, in data that had been saved long ago.',
    failed: { sync: 'The disk answers that fsync has failed. The system will not try to write these bytes again: they may stay in the cache without ever reaching the disk.', write: 'The disk answers that the write has failed.', other: 'The disk reports an error.' },
    stopped: 'The program no longer knows what the disk holds. It stops, and will read everything again when it starts.',
    damaged: 'The log says that these bytes had been saved, and they are unreadable. The program reports the damage and refuses to start: going on would mean forgetting an event without telling anyone.',
    mood: { well: (place) => `The ${place.toLowerCase()} works again.`, refusing: (place) => `The ${place.toLowerCase()} starts to refuse everything.`, overloaded: (place) => `The ${place.toLowerCase()} is overloaded.`, unreachable: (place) => `The ${place.toLowerCase()} no longer answers.` },
    quiet: 'Everything has arrived, and nothing is waiting any more. You can still pull the plug, or watch another life.',
    violations: {
      forgotten: (e) => `The program had accepted ${e}. It no longer knows it.`,
      undelivered: (e) => `${e} was accepted, and will never be delivered.`,
      'shared-id': (e) => `${e} has received an identifier that already belongs to another order. The destination will take one for the other.`,
      'two-ids': (e) => `${e} was accepted twice, under two identifiers. The destination will count two orders.`,
      reused: (e) => `The program says that the key of ${e} belongs to another order.`,
      overtaken: (e) => `An order accepted after ${e} has arrived before it.`,
      altered: () => 'A destination receives something that nobody sent.',
      misaddressed: (e) => `${e} leaves for the wrong destination, or with a wrong signature.`,
      'not-delivered': (e) => `The program says that ${e} is delivered. Its destination never took it.`,
      again: (e) => `The program delivers ${e} again after saying that it was delivered.`,
      risen: (e) => `${e} had been declared dead. It comes back, and may arrive after orders that should have followed it.`,
      'not-dead': (e) => `${e} is among the dead letters, though nobody refused it often enough.`,
      unanswered: (e) => `The program never answers about ${e}.`,
      'new-twice': (e) => `The program says twice that ${e} is new.`,
      'replay-refused': (e) => `${e} is among the dead letters. An operator asks for it to be sent again, and the program refuses.`,
      halts: () => 'The program stops, though the disk did nothing wrong.',
      'refuses-to-start': () => 'The program refuses to start, though the disk has lost nothing that it had confirmed. Everything that waited there is stuck.',
      endless: () => 'The program goes round in circles.',
      panics: () => 'The program crashes on its own.',
    },
  },
  fr: {
    begin: 'Le programme est prêt. Son journal contient deux enregistrements : l’en-tête du fichier et une marque qui dit qu’il a démarré.',
    sent: (e, shop, place) => `La ${shop.toLowerCase()} envoie la commande ${e}, destinée à la ${place.toLowerCase()}.`,
    sentAgain: (e, shop) => `La ${shop.toLowerCase()} n’a pas de reçu pour ${e}, et la renvoie.`,
    closed: (e, shop) => `Le programme ne répond pas. La ${shop.toLowerCase()} renverra ${e}.`,
    lost: (e) => `Un message au sujet de ${e} se perd sur le réseau.`,
    submitted: (e) => `Le programme reçoit ${e}. Avant de répondre, il demande au disque d’écrire la commande, puis de l’enregistrer.`,
    known: (e) => `Le programme connaît déjà ${e} : même clé, même événement, même reçu.`,
    knownEarly: (e) => `Le programme connaît déjà ${e}, mais elle n’est pas encore enregistrée. Cette demande attendra aussi.`,
    queued: (e) => `Le programme reçoit ${e}. Le disque est occupé : ${e} fera partie de sa prochaine écriture.`,
    write: (size) => `Le disque a pris ${size} octets. Ils sont dans son cache, en mémoire : une coupure maintenant les effacerait.`,
    sync: 'fsync est terminé : ce qui était dans le cache est sur le disque.',
    syncNothing: 'fsync est terminé. Il ne restait rien à enregistrer.',
    syncLies: 'Cet fsync répond que tout va bien. Pourtant, il manque encore sur le disque ce que le premier n’a pas pu enregistrer.',
    accepted: (e) => `${e} est enregistrée, donc le programme envoie le reçu.`,
    writtenOnly: (e) => `${e} est écrite, et le programme envoie déjà le reçu.`,
    create: 'Le fichier est plein. Le programme en commence un autre.',
    createFirst: 'Le programme crée de nouveau son fichier.',
    names: 'Les noms des fichiers sont enregistrés aussi.',
    namesNew: 'Le nom du nouveau fichier est enregistré aussi : une coupure ne le ferait plus disparaître.',
    truncate: 'La fin inachevée du journal est coupée.',
    remove: 'Le plus ancien fichier ne sert plus. Le programme le supprime.',
    boot: 'Le programme démarre. Il ne sait rien de ce qui précède, et va l’apprendre de son journal.',
    list: 'Le programme regarde quels fichiers existent.',
    body: 'Le programme relit un événement dans son journal.',
    cleaning: 'Le programme relit son plus ancien fichier, pour recopier à la fin du journal ce qui sert encore.',
    read: (file, records) => `Le programme lit le fichier ${file} : ${intact(records)}.`,
    readCut: (file, records, bytes) =>
      `Le programme lit le fichier ${file} : ${intact(records)}, puis viennent ${bytes} octets qui ne forment pas un enregistrement entier. Aucun enregistrement postérieur ne dit qu’ils avaient été sauvés, c’est donc une écriture interrompue. Le programme va la couper.`,
    readDamage: (file, records) =>
      `Le programme lit le fichier ${file} : ${intact(records)}, puis viennent des octets abîmés. Un enregistrement postérieur dit qu’ils avaient été sauvés, et le programme n’en tient pas compte : il va tout couper.`,
    unopened: 'Le dernier fichier était seulement en cours de création. Le programme le recommence.',
    startMark: 'Le programme note dans son journal qu’il a démarré.',
    rewrite: 'Le programme réécrit la fin du journal sur elle-même. Avoir lu ces octets ne prouve pas qu’ils sont sur le disque.',
    ready: (list) => `Le programme est de nouveau prêt.${list}`,
    recovered: (list) => ` Voici ce que son journal lui a appris : ${list}.`,
    status: { queued: (e) => `${e} reste à livrer`, delivered: (e) => `${e} est livrée`, dead: (e) => `${e} est une lettre morte` },
    holds: (e, shop) => `La ${shop.toLowerCase()} a le reçu de ${e}. À partir de maintenant, Relais en répond.`,
    called: (e, place) => `Le programme appelle la ${place.toLowerCase()} pour livrer ${e}.`,
    taken: (e, place) => `La ${place.toLowerCase()} prend ${e}.`,
    takenAgain: (e, place) => `La ${place.toLowerCase()} reçoit ${e} une fois de plus, sous le même identifiant. Elle peut voir qu’elle l’a déjà.`,
    refused: (e, place) => `La ${place.toLowerCase()} refuse ${e}.`,
    unreachable: (place) => `La ${place.toLowerCase()} ne répond pas.`,
    overloaded: (place) => `La ${place.toLowerCase()} est débordée, et demande du temps.`,
    heard: (e) => `Le programme apprend que ${e} est livrée. Il le note sans attendre fsync : au pire, ${e} sera livrée deux fois.`,
    heardBad: (e) => `${e} n’est pas livrée. Le programme réessaiera plus tard.`,
    tooLate: (e) => `Cette réponse au sujet de ${e} arrive trop tard : le programme ne l’attend plus.`,
    gaveUp: (e) => `Pas de réponse au sujet de ${e} dans le délai. Le programme rappellera.`,
    buried: (e) => `${e} a été refusée trop de fois. Elle rejoint les lettres mortes, et les suivantes peuvent partir.`,
    replay: 'Un opérateur remet la lettre morte dans la file.',
    elapse: 'Du temps passe.',
    killed: 'Le processus est tué. Sa mémoire disparaît, mais le système détient encore ce qu’il avait écrit.',
    cut: 'Le courant saute. La mémoire et le cache sont vides : il ne reste que le disque.',
    partial: 'En gris, les restes d’une écriture interrompue.',
    nothingLost: 'Rien n’attendait dans le cache, donc rien ne manque.',
    gone: (e) => `${e} est perdue. Sa boutique n’a pas de reçu, donc rien n’était promis : elle la renverra.`,
    goneHeld: (e) => `${e} n’est pas sur le disque, alors que son reçu était parti.`,
    safe: (list) => (list.length > 1 ? `${list.join(', ')} sont sur le disque.` : `${list[0]} est sur le disque.`),
    unanswered: (e) => `${e} est sur le disque, même si sa boutique n’en sait encore rien.`,
    rot: 'Un bit s’est abîmé sur le disque, dans des données enregistrées depuis longtemps.',
    failed: { sync: 'Le disque répond que fsync a échoué. Le système n’essaiera plus d’écrire ces octets : ils peuvent rester dans le cache sans jamais atteindre le disque.', write: 'Le disque répond que l’écriture a échoué.', other: 'Le disque signale une erreur.' },
    stopped: 'Le programme ne sait plus ce que contient le disque. Il s’arrête, et relira tout en redémarrant.',
    damaged: 'Le journal dit que ces octets avaient été enregistrés, et ils sont illisibles. Le programme signale le dommage et refuse de démarrer : continuer reviendrait à oublier un événement sans le dire à personne.',
    mood: { well: (place) => `La ${place.toLowerCase()} fonctionne de nouveau.`, refusing: (place) => `La ${place.toLowerCase()} se met à tout refuser.`, overloaded: (place) => `La ${place.toLowerCase()} est débordée.`, unreachable: (place) => `La ${place.toLowerCase()} ne répond plus.` },
    quiet: 'Tout est arrivé, et plus rien n’attend. Vous pouvez encore débrancher, ou regarder une autre vie.',
    violations: {
      forgotten: (e) => `Le programme avait accepté ${e}. Il ne la connaît plus.`,
      undelivered: (e) => `${e} a été acceptée, et ne sera jamais livrée.`,
      'shared-id': (e) => `${e} a reçu un identifiant qui appartient déjà à une autre commande. La destination prendra l’une pour l’autre.`,
      'two-ids': (e) => `${e} a été acceptée deux fois, sous deux identifiants. La destination comptera deux commandes.`,
      reused: (e) => `Le programme dit que la clé de ${e} appartient à une autre commande.`,
      overtaken: (e) => `Une commande acceptée après ${e} est arrivée avant elle.`,
      altered: () => 'Une destination reçoit quelque chose que personne n’a envoyé.',
      misaddressed: (e) => `${e} part vers la mauvaise destination, ou avec une mauvaise signature.`,
      'not-delivered': (e) => `Le programme dit que ${e} est livrée. Sa destination ne l’a jamais prise.`,
      again: (e) => `Le programme livre encore ${e} après avoir dit qu’elle était livrée.`,
      risen: (e) => `${e} avait été déclarée morte. Elle revient, et risque d’arriver après des commandes qui devaient la suivre.`,
      'not-dead': (e) => `${e} est parmi les lettres mortes, alors que personne ne l’a refusée assez souvent.`,
      unanswered: (e) => `Le programme ne répond jamais au sujet de ${e}.`,
      'new-twice': (e) => `Le programme dit deux fois que ${e} est nouvelle.`,
      'replay-refused': (e) => `${e} est parmi les lettres mortes. Un opérateur demande à la renvoyer, et le programme refuse.`,
      halts: () => 'Le programme s’arrête, alors que le disque n’a rien à se reprocher.',
      'refuses-to-start': () => 'Le programme refuse de démarrer, alors que le disque n’a rien perdu de ce qu’il avait confirmé. Tout ce qui attendait là est bloqué.',
      endless: () => 'Le programme tourne en rond.',
      panics: () => 'Le programme plante de lui-même.',
    },
  },
};

/** Events whose record can be read on the disk. */
function onDisk(state) {
  const letters = new Set();
  for (const { platter } of state.files) {
    for (const { kind, event } of platter.records) if (event && (kind === 'event' || kind === 'settled')) letters.add(event);
  }
  return letters;
}

/** Sentences for the last step. `action` is its text form, `texts` the labels of the page. */
export function narrate(lang, texts, before, now, action) {
  const t = say[lang];
  if (now.violation) return [t.violations[now.violation.reason](now.violation.event)];
  if (!before) return [t.begin];
  if (action === '') return [t.quiet];

  const event = (letter) => now.events.find((known) => known.letter === letter);
  const shop = (letter) => texts.sender(event(letter).producer);
  const place = (letter) => texts.places[event(letter).destination];
  const facts = now.facts;
  const has = (name) => facts.find(({ fact }) => fact === name);
  const lines = [];

  switch (action[0]) {
    case 'x': {
      lines.push(t.cut);
      const { sectors, lengths, names } = now.stakes;
      if (!sectors.length && !lengths.length && !names.length) return [t.cut, t.nothingLost];
      const saved = onDisk(now);
      const alive = now.events.filter(({ letter, accepted }) => saved.has(letter) && accepted).map(({ letter }) => letter);
      if (alive.length) lines.push(t.safe(alive));
      const known = new Set(before.events.filter(({ number }) => number !== null).map(({ letter }) => letter));
      for (const { cache } of before.files) for (const record of cache.records) if (record.kind === 'event') known.add(record.event);
      for (const letter of known) {
        const { accepted, stage } = before.events.find((other) => other.letter === letter);
        if (!saved.has(letter) && stage !== 'delivered') lines.push(accepted ? t.goneHeld(letter) : t.gone(letter));
        else if (saved.has(letter) && !accepted) lines.push(t.unanswered(letter));
      }
      if (now.files.some(({ platter }) => platter.flaw && platter.flaw.witness === null)) lines.push(t.partial);
      return lines;
    }
    case 'k':
      return [t.killed];
    case 'b':
      return [t.boot];
    case 'o':
      return [t.rot];
    case 'm': {
      const { name } = now.lanes[Number(action[1])];
      return [t.mood[now.lanes[Number(action[1])].mood](texts.places[name === 'bank' ? 0 : 1])];
    }
    case 'p':
      return [t.replay];
  }

  for (const { fact, event: letter, again, order, segment, size, failed } of facts) {
    if (fact === 'sent') lines.push(again ? t.sentAgain(letter, shop(letter)) : t.sent(letter, shop(letter), place(letter)));
    else if (fact === 'closed') lines.push(t.closed(letter, shop(letter)));
    else if (fact === 'lost') lines.push(t.lost(letter));
    else if (fact === 'submitted') {
      if (again) lines.push(has('replied') ? t.known(letter) : t.knownEarly(letter));
      else lines.push(now.queue.length > before.queue.length ? t.submitted(letter) : t.queued(letter));
    } else if (fact === 'disk' && failed) lines.push(t.failed[order] ?? t.failed.other);
    else if (fact === 'disk') lines.push(...disk(t, before, now, { order, segment, size }));
    else if (fact === 'replied' && !has('submitted')) lines.push(has('disk').order === 'write' ? t.writtenOnly(letter) : t.accepted(letter));
    else if (fact === 'holds') lines.push(t.holds(letter, shop(letter)));
    else if (fact === 'called') lines.push(t.called(letter, place(letter)));
    else if (fact === 'taken') lines.push(again ? t.takenAgain(letter, place(letter)) : t.taken(letter, place(letter)));
    else if (fact === 'turned-down') lines.push(t.refused(letter, place(letter)));
    else if (fact === 'unreachable') lines.push(t.unreachable(place(letter)));
    else if (fact === 'overloaded') lines.push(t.overloaded(place(letter)));
    else if (fact === 'heard' && !has('too-late')) lines.push(again ? t.heard(letter) : t.heardBad(letter));
    else if (fact === 'too-late') lines.push(t.tooLate(letter));
    else if (fact === 'gave-up') lines.push(t.gaveUp(letter));
    else if (fact === 'buried') lines.push(t.buried(letter));
    else if (fact === 'halted') lines.push(now.halt === 'Disk' ? t.stopped : t.damaged);
    else if (fact === 'ready') {
      const known = now.events.filter(({ stage }) => stage).map(({ letter: e, stage }) => t.status[stage](e));
      lines.push(t.ready(known.length ? t.recovered(known.join(', ')) : ''));
    }
  }
  return lines.length ? lines : [t.elapse];
}

function disk(t, before, now, { order, segment, size }) {
  if (order === 'write') {
    if (before.ready) return [t.write(size)];
    const starts = ({ files }) => files.flatMap(({ cache }) => cache.records).filter(({ kind }) => kind === 'start').length;
    return [starts(now) > starts(before) ? t.startMark : t.rewrite];
  }
  if (order === 'sync') {
    const late = ({ files }) => files.some(({ visible, cache, platter }) => visible && cache.hex !== platter.hex);
    return [late(now) ? t.syncLies : late(before) ? t.sync : t.syncNothing];
  }
  if (order === 'create') return [before.ready ? t.create : t.createFirst];
  if (order === 'sync-names') return [before.files.some(({ named, visible }) => visible && !named) ? t.namesNew : t.names];
  if (order === 'truncate') return [t.truncate];
  if (order === 'remove') return [t.remove];
  if (order === 'list') return [t.list];
  if (before.ready) return [size > 0 && now.queue.some((next) => next.order === 'write') ? t.cleaning : t.body];

  const { records, cut, unopened } = now.report;
  const found = records - before.report.records;
  if (cut && !before.report.cut) {
    const { platter } = now.files.find((file) => file.segment === cut.segment);
    const damaged = platter.flaw && platter.flaw.witness !== null;
    return [damaged ? t.readDamage(segment, found) : t.readCut(segment, found, cut.bytes)];
  }
  return unopened ? [t.read(segment, found), t.unopened] : [t.read(segment, found)];
}
