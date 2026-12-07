(function (root) {
  "use strict";

  function pairLines(lines) {
    const rows = [];
    let old = [];
    let added = [];
    const flush = () => {
      for (let i = 0; i < Math.max(old.length, added.length); i++) {
        rows.push({old: old[i] ?? null, new: added[i] ?? null});
      }
      old = [];
      added = [];
    };
    lines.forEach((line, index) => {
      if (line.type === "remove") {
        if (added.length) flush();
        old.push(index);
      } else if (line.type === "add") {
        added.push(index);
      } else {
        flush();
        rows.push(line.type === "context" ? {old: index, new: index} : {meta: index});
      }
    });
    flush();
    return rows;
  }

  function rangeFor(lines, side, from, to) {
    if (!['old', 'new'].includes(side) || !Number.isInteger(from) || !Number.isInteger(to)) return null;
    const first = Math.min(from, to);
    const last = Math.max(from, to);
    if (first < 0 || last >= lines.length) return null;
    const numbers = lines.slice(first, last + 1).map(line => line[side + '_line']).filter(number => number != null);
    if (!numbers.length || numbers.some((number, i) => i > 0 && number !== numbers[i - 1] + 1)) return null;
    return {start_line: numbers[0], end_line: numbers[numbers.length - 1]};
  }

  function wordRanges(before, after) {
    if (before === after) return {old: [], new: []};
    const tokens = text => Array.from(text.matchAll(/[\p{L}\p{N}_]+|\s+|[^\s]/gu));
    const old = tokens(before);
    const added = tokens(after);
    const width = added.length + 1;
    const maxComparisonCells = 65536;
    if ((old.length + 1) * width > maxComparisonCells) return null;
    const lengths = new Uint16Array((old.length + 1) * width);
    for (let i = old.length - 1; i >= 0; i--) {
      for (let j = added.length - 1; j >= 0; j--) {
        lengths[i * width + j] = old[i][0] === added[j][0]
          ? 1 + lengths[(i + 1) * width + j + 1]
          : Math.max(lengths[(i + 1) * width + j], lengths[i * width + j + 1]);
      }
    }
    const ranges = {old: [], new: []};
    const append = (side, token) => {
      const list = ranges[side];
      const end = token.index + token[0].length;
      if (list.length && list[list.length - 1][1] === token.index) list[list.length - 1][1] = end;
      else list.push([token.index, end]);
    };
    let i = 0;
    let j = 0;
    while (i < old.length || j < added.length) {
      if (i < old.length && j < added.length && old[i][0] === added[j][0]) { i++; j++; }
      else if (i < old.length && (j === added.length || lengths[(i + 1) * width + j] >= lengths[i * width + j + 1])) {
        append('old', old[i++]);
      } else append('new', added[j++]);
    }
    return ranges;
  }

  function moveSelection(lines, selection, key, extend = false) {
    if (!['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(key)) return null;
    const exists = (index, side) => Number.isInteger(index) && index >= 0 && index < lines.length &&
      ['context', 'remove', 'add'].includes(lines[index].type) && lines[index][side + '_line'] != null;
    if (!selection) {
      const preferred = key === 'ArrowLeft' ? 'old' : 'new';
      const index = lines.findIndex((_, i) => exists(i, preferred) || exists(i, preferred === 'old' ? 'new' : 'old'));
      if (index < 0) return null;
      const side = exists(index, preferred) ? preferred : preferred === 'old' ? 'new' : 'old';
      return {side, from: index, to: index};
    }
    const {side, from, to} = selection;
    if (!['old', 'new'].includes(side) || !exists(from, side) || !exists(to, side)) return null;
    if (key === 'ArrowLeft' || key === 'ArrowRight') {
      const nextSide = key === 'ArrowLeft' ? 'old' : 'new';
      if (nextSide === side) return null;
      const pair = pairLines(lines).find(row => row[side] === to);
      const next = pair ? pair[nextSide] : null;
      return next != null && exists(next, nextSide) ? {side: nextSide, from: next, to: next} : null;
    }
    const step = key === 'ArrowDown' ? 1 : -1;
    for (let index = to + step; index >= 0 && index < lines.length; index += step) {
      if (!exists(index, side)) continue;
      if (extend && !rangeFor(lines, side, from, index)) return null;
      return {side, from: extend ? from : index, to: index};
    }
    return null;
  }

  // Gives each row of a file to the first range holding it, so one hunk can
  // feed several steps. A row's place is its after-side number; a removed
  // row takes the after-side number where it was removed; a deleted file's
  // hunk (+0,0) uses before-side numbers. A changed row
  // outside every range goes to rest; a context row follows the nearest
  // changed row (the later one on a tie); a hunk header follows the row after
  // it, the file's preamble its first hunk header, and other metadata the row
  // before. Every row lands in exactly one part
  // or in rest, so nothing in the diff goes unshown.
  function guideParts(lines, ranges) {
    const hunks = [];
    lines.forEach((line, index) => {
      if (!hunks.length || (line.type === "meta" && line.text.startsWith("@@ "))) hunks.push([]);
      hunks[hunks.length - 1].push(index);
    });
    const owner = new Array(lines.length).fill(-1);
    const rangeOf = (place) => place === null ? -1 : ranges.findIndex(([start, end]) => start <= place && place <= end);
    for (const rows of hunks) {
      const header = /^@@ -\S+ \+(\d+)(?:,(\d+))?/.exec(lines[rows[0]].text);
      const side = header && header[1] === "0" && header[2] === "0" ? "old_line" : "new_line";
      const places = rows.map(() => null);
      let next = null;
      for (let k = rows.length - 1; k >= 0; k--) {
        const line = lines[rows[k]];
        const own = line[side] ?? null;
        if (own !== null) next = own;
        places[k] = own !== null ? own : line.type === "remove" ? next : null;
      }
      let previous = header ? Math.max(Number(header[1]), 1) : null;
      places.forEach((place, k) => {
        if (place === null && lines[rows[k]].type === "remove") places[k] = previous;
        else if (place !== null) previous = place;
      });
      const changed = rows.map((row, k) => ["add", "remove"].includes(lines[row].type) ? k : -1).filter((k) => k >= 0);
      rows.forEach((row, k) => {
        const line = lines[row];
        if (line.type === "add" || line.type === "remove") owner[row] = rangeOf(places[k]);
      });
      rows.forEach((row, k) => {
        if (lines[row].type !== "context") return;
        const inside = rangeOf(places[k]);
        if (inside >= 0 || !changed.length) { owner[row] = inside; return; }
        const nearest = changed.reduce((best, c) => Math.abs(c - k) <= Math.abs(best - k) ? c : best);
        owner[row] = owner[rows[nearest]];
      });
      rows.forEach((row, k) => {
        if (lines[row].type !== "meta") return;
        const header = lines[row].text.startsWith("@@ ");
        const neighbour = header ? rows.slice(k + 1).find((r) => lines[r].type !== "meta") : rows[k - 1];
        owner[row] = neighbour === undefined ? -1 : owner[neighbour];
      });
    }
    const first = lines.findIndex((line) => line.type === "meta" && line.text.startsWith("@@ "));
    for (let row = 0; row < first; row++) owner[row] = owner[first];
    const parts = ranges.map(() => []);
    const rest = [];
    owner.forEach((index, row) => (index < 0 ? rest : parts[index]).push(row));
    return {parts, rest};
  }

  function screenshotScenarios(ui) {
    const list = Array.isArray(ui) ? ui : [ui];
    return list.map((item, index) => {
      const prefix = "api/screenshots/" + (Array.isArray(ui) ? index + 1 + "-" : "");
      return {scenario: item.scenario, before_unavailable: item.before_unavailable,
        before: prefix + "before.png", after: prefix + "after.png"};
    });
  }

  function markdownView(lines, blocks) {
    const items = blocks.map(block => ({kind: "block", block, changed: false, from: null, to: null}));
    const blockAt = number => blocks.findIndex(block => block.start <= number && number <= block.end);
    lines.forEach((line, index) => {
      const item = line.new_line == null ? null : items[blockAt(line.new_line)];
      if (!item) return;
      if (line.type === "add") item.changed = true;
      if (item.from === null) item.from = index;
      item.to = index;
    });
    for (const item of items) if (!item.changed) item.from = item.to = null;
    const removed = [];
    let previous = 0;
    let run = null;
    lines.forEach((line, index) => {
      if (line.type === "remove") {
        if (!run) run = {kind: "removed", rows: [], anchor: previous + 1};
        run.rows.push(index);
        return;
      }
      if (run) { removed.push(run); run = null; }
      if (line.new_line != null) previous = line.new_line;
    });
    if (run) removed.push(run);
    const out = [];
    let next = 0;
    for (const item of items) {
      while (next < removed.length && removed[next].anchor <= item.block.end) out.push(removedItem(removed[next++], lines));
      out.push(item);
    }
    while (next < removed.length) out.push(removedItem(removed[next++], lines));
    return out;
  }

  function removedItem(run, lines) {
    return {kind: "removed", text: run.rows.map(row => lines[row].text).join("\n"),
      from: run.rows[0], to: run.rows[run.rows.length - 1]};
  }

  const api = {pairLines, rangeFor, wordRanges, moveSelection, guideParts, screenshotScenarios, markdownView};
  root.ReviewDiff = api;
  if (typeof module !== "undefined" && module.exports) module.exports = api;
})(globalThis);
