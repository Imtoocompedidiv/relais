// Draws the files as programs see them, in the cache, and as the disk keeps
// them. Both drawings have the same lines, so that they compare at a glance.

const SECTOR = 16;

const element = (tag, name, ...children) => {
  const node = document.createElement(tag);
  if (name) node.className = name;
  node.append(...children);
  return node;
};

const glyph = (hex) => {
  const code = Number.parseInt(hex, 16);
  return code > 32 && code < 127 ? String.fromCharCode(code) : code === 32 ? '\u00a0' : '\u00b7';
};

export const fileName = (segment) => `${String(segment).padStart(10, '0')}.log`;

/** For each byte: the record it belongs to, whether it opens it, whether it is in its head. */
function owners({ hex, records, flaw }) {
  const bytes = Array.from({ length: hex.length / 2 }, (_, at) => ({ hex: hex.slice(at * 2, at * 2 + 2) }));
  for (const record of records) {
    for (let at = 0; at < record.size; at += 1) Object.assign(bytes[record.offset + at], { record, first: at === 0, head: at < 25 });
  }
  if (flaw) for (let at = flaw.offset; at < bytes.length; at += 1) bytes[at].bad = true;
  return bytes;
}

/** Where to print the name of a record: over its head, whose bytes mean nothing to the eye. */
function place(offset, width, perLine) {
  const column = offset % perLine;
  const head = 25;
  if (column + Math.min(width, head) <= perLine || width > head) return offset;
  const nextLine = offset - column + perLine;
  return nextLine + width <= offset + head ? nextLine : offset;
}

/**
 * `side` is 'cache' or 'platter'. `fate`, when the visitor decides what a power
 * cut has left, gives for each sector of a file whether it was saved, and what
 * to do when it is clicked.
 */
export function drawSide(state, side, { perLine, texts, arrived, fate, reading }) {
  const files = state.files.filter((file) => (side === 'cache' ? file.visible : true));
  if (!files.length) return [element('p', 'empty', texts.noFile)];
  let rank = 0;
  return files.map((file) => {
    const { segment, named, visible, dirty, cache, platter } = file;
    const content = side === 'cache' ? cache : platter;
    const bytes = owners(content);
    const choices = fate?.sectors.filter((choice) => choice.segment === segment && choice.sector !== null) ?? [];
    const length = Math.max(cache.hex.length, platter.hex.length, ...choices.map(({ end }) => end * 2)) / 2;
    const lines = Math.max(1, Math.ceil(length / perLine));
    const pending = new Set(dirty);

    const labels = new Map();
    for (const record of content.records) {
      const text = texts.kinds[record.kind](record.event);
      labels.set(place(record.offset, Math.ceil(text.length * 0.72) + 1, perLine), { text, record });
    }

    const body = element('div', 'lines');
    for (let line = 0; line < lines; line += 1) {
      const row = element('div', 'line');
      for (let sector = (line * perLine) / SECTOR; sector < ((line + 1) * perLine) / SECTOR; sector += 1) {
        row.append(drawSector(sector));
      }
      body.append(row);
    }

    const note = side === 'platter' && !named ? texts.unnamed : side === 'platter' && !visible ? texts.removed : '';
    const caption = element('p', 'file-name', fileName(segment));
    if (note) caption.append(' ', element('span', 'note', note));
    return element('section', `file${side === 'platter' && !named ? ' unnamed' : ''}`, caption, body);

    function drawSector(sector) {
      const choice = choices.find((known) => known.sector === sector);
      const node = element(choice ? 'button' : 'span', 'sector');
      const from = sector * SECTOR;
      if (choice) {
        node.type = 'button';
        node.classList.add(choice.kept ? 'saved' : 'lost');
        node.setAttribute('aria-pressed', choice.kept);
        node.setAttribute('aria-label', texts.sector(sector + 1, choice.kept));
        node.dataset.bit = choice.bit;
        node.addEventListener('click', () => fate.toggle(choice.bit));
      } else if (pending.has(sector)) node.classList.add(side === 'cache' ? 'dirty' : 'missing');
      if (side === 'platter' && arrived?.has(`${segment}/${sector}`)) node.classList.add('arrived');
      for (let at = from; at < from + SECTOR; at += 1) node.append(drawByte(at));
      return node;
    }

    function drawByte(at) {
      const byte = bytes[at];
      const node = element('i');
      if (!byte) {
        node.className = 'void';
        return node;
      }
      const { record, first, head, bad, hex } = byte;
      if (bad) node.className = 'bad';
      else if (record) node.className = `${head ? 'head' : 'body'}${first ? ' first' : ''}`;
      node.textContent = head && !bad ? '' : glyph(hex);
      const label = labels.get(at);
      if (label) {
        const tag = element('b', `tag ${label.record.kind}`, label.text);
        node.append(tag);
      }
      if (reading && first) {
        node.classList.add('read');
        node.style.setProperty('--rank', rank);
        rank += 1;
      }
      return node;
    }
  });
}

/** The same log as a table, for those who want every byte. */
export function listRecords(state, texts) {
  const table = element('table', 'records');
  const head = element('tr', '', ...texts.columns.map((name) => element('th', '', name)));
  head.childNodes.forEach((cell) => cell.setAttribute('scope', 'col'));
  table.append(element('thead', '', head));
  const body = element('tbody');
  for (const { platter } of state.files) {
    for (const { offset, size, durable, kind, event } of platter.records) {
      const hex = platter.hex.slice(offset * 2, (offset + size) * 2).replace(/(..)(?=.)/g, '$1 ');
      const cells = [platter.start + offset, size, texts.kinds[kind](event), durable, element('code', '', hex)];
      body.append(element('tr', '', ...cells.map((cell) => element('td', '', cell instanceof Node ? cell : String(cell)))));
    }
    if (platter.flaw) {
      const { offset } = platter.flaw;
      const hex = platter.hex.slice(offset * 2).replace(/(..)(?=.)/g, '$1 ');
      const cells = [platter.start + offset, platter.hex.length / 2 - offset, texts.legend.bad, '', element('code', '', hex)];
      body.append(element('tr', 'flawed', ...cells.map((cell) => element('td', '', cell instanceof Node ? cell : String(cell)))));
    }
  }
  table.append(body);
  return table;
}
