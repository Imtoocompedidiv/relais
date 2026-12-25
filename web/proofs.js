/** What was checked, what came out and with which command: the rows of a table
 * that the page and the README files share. */
export function proofs(texts, { lives, exhaustive, faults, kill, plug }, count) {
  const { campaigns } = faults[0];
  return [
    [...texts.proofs.lives(lives, count), `lab lives --count ${lives.lives}`],
    [...texts.proofs.exhaustive(exhaustive, count), 'cargo test --release --package simulator every_power_cut'],
    [...texts.proofs.faults({ faults: faults.length, campaigns }, count), `lab faults --campaigns ${campaigns}`],
    [...texts.proofs.kill(kill, count), `lab kill --kills ${kill.kills}`],
    [...texts.proofs.plug(plug, count), `lab plug --cuts ${plug.cuts}`],
  ];
}

export const longDate = (lang, date) =>
  new Intl.DateTimeFormat(lang === 'en' ? 'en-GB' : lang, { dateStyle: 'long', timeZone: 'UTC' }).format(new Date(date));
