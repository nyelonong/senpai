"use strict";

const MAP_COLUMNS = 3;
const KIND_WORDS = {new: "new", changed: "changed", same: "unchanged", removed: "removed"};
const GATE_WORDS = {pass: "yes", stop: "no", idle: "not reached"};
const SOURCE_WORDS = {commit: "Written in the commit", code: "Read from the code", person: "A person decided this", guess: "The agent's guess"};
const SVG = "http://www.w3.org/2000/svg";
const GUIDE_WORDS = {
  en: {
    story: "Story", allCode: "All code", hint: "Click a box to see its code.", decide: "Your decision", existing: "Old code that also changes",
    files: (count) => count + (count === 1 ? " file" : " files"), tests: (count) => count + (count === 1 ? " test file" : " test files"), drawing: "Loading diagram…",
    notDrawn: "The diagram could not be drawn. Click a step to see its code.",
    place: "Show this file in All code", before: " · before the change", unchanged: "This line is outside the change, so it takes no comment.",
    guide: "Guide", chapters: (count) => count + (count === 1 ? " chapter" : " chapters"), change: "The change", overview: "Overview",
    authored: "Agent-authored explanation · Check the actual diff; this is not verified behavior.",
    position: (number, count) => "Chapter " + number + " of " + count, reviewed: "Reviewed chapter (reading progress only)",
    lines: "lines", rest: "Other lines", restNote: "Changes in this chapter that no step covers", nothing: "No changed lines fall in this range.",
  },
  id: {
    story: "Cerita", allCode: "Semua kode", hint: "Klik kotak untuk melihat kodenya.", decide: "Yang perlu diputuskan", existing: "Kode lama yang ikut berubah",
    files: (count) => count + " file", tests: (count) => count + " file tes", drawing: "Memuat diagram…",
    notDrawn: "Diagram tidak bisa digambar. Klik satu langkah untuk melihat kodenya.",
    place: "Tampilkan file ini di Semua kode", before: " · sebelum perubahan", unchanged: "Baris ini di luar perubahan, jadi tidak bisa dikomentari.",
    guide: "Panduan", chapters: (count) => count + " bagian", change: "Perubahannya", overview: "Ringkasan",
    authored: "Penjelasan dari agent · Cek diff aslinya; ini bukan perilaku yang sudah dibuktikan.",
    position: (number, count) => "Bagian " + number + " dari " + count, reviewed: "Bagian ini sudah dibaca (hanya penanda)",
    lines: "baris", rest: "Baris lain", restNote: "Perubahan di bagian ini yang tidak masuk langkah mana pun", nothing: "Tidak ada baris yang berubah di rentang ini.",
  },
};
const MAX_OPEN_FILES = 5;

function forwardArrows(boxes, arrows) {
  const seen = new Map();
  const back = new Set();
  const visit = (box) => {
    seen.set(box, "open");
    for (const arrow of arrows.filter(({from}) => from === box)) {
      if (seen.get(arrow.to) === "open") back.add(arrow);
      else if (!seen.has(arrow.to)) visit(arrow.to);
    }
    seen.set(box, "done");
  };
  for (const box of boxes) if (!seen.has(box)) visit(box);
  return arrows.filter((arrow) => !back.has(arrow));
}

function mapLevels(boxes, arrows) {
  const levels = new Map();
  const level = (box) => {
    if (!levels.has(box)) levels.set(box, Math.max(-1, ...arrows.filter(({to}) => to === box).map(({from}) => level(from))) + 1);
    return levels.get(box);
  };
  boxes.forEach(level);
  for (const box of boxes) {
    const next = arrows.filter(({from}) => from === box).map(({to}) => levels.get(to));
    if (next.length && !arrows.some(({to}) => to === box)) levels.set(box, Math.min(...next) - 1);
  }
  return levels;
}

function pickColumns(wanted, columns) {
  let best = null;
  const choose = (picked, cost) => {
    if (picked.length === wanted.length) {
      if (!best || cost < best.cost) best = {picked, cost};
      return;
    }
    for (let column = picked.length ? picked[picked.length - 1] + 1 : 0; column < columns; column++) {
      choose([...picked, column], cost + Math.abs(column - wanted[picked.length]));
    }
  };
  choose([], 0);
  return best.picked;
}

function isGapBesideColumn(lane) { return !Number.isInteger(lane); }

function pickLane(row, columns, at, target) {
  const isFree = (lane) => !row.some(({column, span}) => lane >= column && lane <= column + span - 1);
  const lanes = [];
  for (let lane = -0.5; lane < columns; lane += 0.5) if (isFree(lane)) lanes.push(lane);
  const cost = (lane) => Math.abs(lane - at) + Math.abs(lane - target) / 2 + (isGapBesideColumn(lane) ? 0.3 : 0);
  return lanes.reduce((best, lane) => cost(lane) < cost(best) ? lane : best);
}

function mapLayout(boxes, arrows) {
  const forward = forwardArrows(boxes, arrows);
  const levels = mapLevels(boxes, forward);
  const groups = [];
  for (const box of boxes) (groups[levels.get(box)] ||= []).push(box);
  const columns = Math.min(MAP_COLUMNS, Math.max(...groups.map((group) => group.length)));
  const places = {};
  const middle = (box) => places[box].column + (places[box].span - 1) / 2;
  const rows = [];
  for (const group of groups) {
    const above = (box) => forward.filter(({to}) => to === box).map(({from}) => middle(from));
    const wanted = new Map(group.map((box, index) => {
      const from = above(box);
      if (from.length) return [box, from.reduce((sum, at) => sum + at, 0) / from.length];
      return [box, rows.length ? columns - 1 : index + Math.max(0, Math.floor((columns - group.length) / 2))];
    }));
    const sorted = [...group].sort((a, b) => wanted.get(a) - wanted.get(b));
    for (let start = 0; start < sorted.length; start += columns) {
      const row = sorted.slice(start, start + columns);
      const picked = pickColumns(row.map((box) => wanted.get(box)), columns);
      row.forEach((box, k) => { places[box] = {row: rows.length, column: picked[k], span: 1}; });
      const from = above(row[0]);
      if (row.length === 1 && from.length > 1) {
        const first = Math.floor(Math.min(...from));
        places[row[0]] = {row: rows.length, column: first, span: Math.ceil(Math.max(...from)) - first + 1};
      }
      rows.push(row.map((box) => places[box]));
    }
  }
  return {columns, places, arrows: arrows.map(({from, to}) => {
    const [start, end] = [places[from].row, places[to].row];
    const step = end > start ? 1 : -1;
    const lanes = [];
    let at = middle(from);
    for (let row = start + step; row !== end; row += step) {
      at = pickLane(rows[row], columns, at, middle(to));
      lanes.push(at);
    }
    return {from, to, isBack: step < 0, lanes};
  })};
}

function snippetRows(lines, code) {
  const side = code.side === "before" ? "old_line" : "new_line";
  const at = new Map();
  lines.forEach((line, index) => { if (line.type !== "meta" && line[side] != null) at.set(line[side], index); });
  return code.rows.map((text, k) => ({number: code.lines[0] + k, text, index: at.get(code.lines[0] + k) ?? null}));
}

function gateStates(gates, {stops_at: stop}) {
  const end = stop === undefined ? gates.length : gates.indexOf(stop);
  return gates.map((_, index) => index < end ? "pass" : index === end ? "stop" : "idle");
}

function isInVersion(kind, isAfter) {
  return kind !== (isAfter ? "removed" : "new");
}

function isStory() { return state.data?.guide?.version === 3; }
function isLinked() { return isStory() || state.data?.guide?.version === 2; }
function isStoryView() { return state.reviewView === "story"; }
function isSectionView() { return isStoryView() || state.reviewView.startsWith("section-"); }
function codeView() { return isLinked() ? "guided" : "diff"; }
function guideWords() { return GUIDE_WORDS[state.data?.guide?.language] || GUIDE_WORDS.en; }

function reviewViews() {
  if (isStory()) return ["story", "guided"];
  return isLinked() ? [...state.data.guide.sections.map((_, index) => "section-" + index), "guided"] : ["diff", "guided"];
}

function guidePart(id) { return state.data.guide.parts.find((part) => part.id === id); }

function openLinkedGuide() {
  if (!isLinked()) return;
  const {sections} = state.data.guide;
  const {story, allCode} = guideWords();
  const names = isStory() ? [story, allCode] : [...sections.map(({name}) => name), allCode].map((name, index) => index + 1 + ". " + name);
  const views = reviewViews().slice(0, -1);
  const tabs = views.map((view, index) => {
    const tab = document.createElement("button");
    tab.id = "tab-" + view;
    tab.textContent = names[index];
    tab.setAttribute("role", "tab");
    tab.setAttribute("aria-controls", "diff");
    tab.setAttribute("aria-selected", index ? "false" : "true");
    tab.tabIndex = index ? -1 : 0;
    tab.addEventListener("click", () => setReviewView(view));
    tab.addEventListener("keydown", onReviewTabKey);
    return tab;
  });
  el("tab-diff").before(...tabs);
  el("tab-diff").hidden = true;
  el("tab-guided").textContent = names[views.length];
  document.body.classList.add("linked");
  state.reviewView = views[0];
}

function stepGuide(step) {
  const views = reviewViews();
  const next = views[views.indexOf(state.reviewView) + step];
  if (next) setReviewView(next);
}

function showGuideTab(view) {
  el("tab-" + view).scrollIntoView({block: "nearest", inline: "center"});
  if (matchMedia("(max-width:760px)").matches) el("review-pane").scrollIntoView({block: "start"});
}

function firstLook(section) {
  if (section.kind === "sequence") return {part: section.steps[0].part, step: 0};
  if (section.kind === "cases") return {part: caseGate(section, 0), chosen: 0};
  if (section.kind === "reasons") return {part: section.reasons[0].part, key: "reason-0"};
  const shown = section.boxes.filter((id) => isInVersion(guidePart(id).kind, true));
  const touched = shown.filter((id) => guidePart(id).kind !== "same");
  return {part: touched.find((id) => guidePart(id).code.length) ?? touched[0] ?? shown[0] ?? section.boxes[0], isAfter: shown.length > 0};
}

function caseGate(section, index) {
  return section.cases[index].stops_at ?? section.gates[section.gates.length - 1];
}

function currentSection() {
  const index = Number(state.reviewView.slice("section-".length));
  const section = state.data.guide.sections[index];
  return {index, section, look: state.sections[index] ||= firstLook(section)};
}

function make(tag, className, ...children) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  node.append(...children);
  return node;
}

function clickable(className, run, ...children) {
  const button = make("button", className, ...children);
  button.type = "button";
  button.addEventListener("click", run);
  return button;
}

function choose(change) {
  const {look} = currentSection();
  Object.assign(look, {say: null}, change(look));
  drawSection();
}

function guideButton(key, className, change, ...children) {
  const button = clickable(className, () => choose(change), ...children);
  button.dataset.key = key;
  return button;
}

function partButton(key, className, change, ...children) {
  const button = clickable(className, () => { choose(change); showPaneBelow(); }, ...children);
  button.dataset.key = key;
  return button;
}

function showPaneBelow() {
  const pane = el("diff").querySelector(".guide-pane");
  if (pane.offsetTop > el("diff").querySelector(".guide-picture").offsetTop) pane.scrollIntoView({block: "start"});
}

function pressable(button, isPressed) {
  button.setAttribute("aria-pressed", isPressed ? "true" : "false");
  return button;
}

function renderGuideSection(host) {
  const {index, section} = currentSection();
  const {sections, ui} = state.data.guide;
  const next = clickable("guide-next", () => stepGuide(1), "Next: " + (sections[index + 1]?.name ?? "All code"));
  const left = make("div", "guide-left", make("h2", "", section.title), make("p", "guide-lead", section.summary), make("div", "guide-picture"));
  if (ui && !index) left.append(renderGuideScreenshots(ui));
  left.append(next, make("p", "guide-origin", "The agent wrote the explanation. senpai took the code from the change."));
  host.append(left, make("div", "guide-pane"));
  drawSection();
}

const PICTURES = {map: mapPicture, sequence: sequencePicture, cases: casesPicture, reasons: reasonsPicture};

function drawSection() {
  const {section, look} = currentSection();
  const host = el("diff");
  const focused = document.activeElement?.dataset?.key;
  host.querySelector(".guide-picture").replaceChildren(...PICTURES[section.kind](section, look));
  host.querySelector(".guide-pane").replaceChildren(...partPane(guidePart(look.part), look));
  if (section.kind === "map") keepArrows(section, look);
  if (focused) host.querySelector('[data-key="' + focused + '"]')?.focus({preventScroll: true});
  markThreadedRows();
  paintSelection();
}

function mapPicture(section, look) {
  const {isAfter} = look;
  const layout = mapLayout(section.boxes, section.arrows || []);
  const kinds = section.boxes.map((id) => guidePart(id).kind);
  const map = make("div", "guide-map");
  map.style.gridTemplateColumns = "repeat(" + layout.columns + ",minmax(0,1fr))";
  map.append(document.createElementNS(SVG, "svg"), ...section.boxes.map((id) => {
    const {name, kind} = guidePart(id);
    const {row, column, span} = layout.places[id];
    const box = partButton("part-" + id, "guide-box " + (isAfter ? kind : "same"), () => ({part: id}), make("b", "", name));
    if (isAfter) box.append(make("small", "", KIND_WORDS[kind]));
    box.style.gridRow = String(row + 1);
    box.style.gridColumn = column + 1 + " / span " + span;
    if (!isInVersion(kind, isAfter)) box.style.visibility = "hidden";
    return pressable(box, look.part === id);
  }));
  if (!kinds.includes("new") && !kinds.includes("removed")) return [map];
  const version = (key, label, isAfterNext) => pressable(guideButton(key, "", ({part}) => {
    const isShown = (id) => isInVersion(guidePart(id).kind, isAfterNext);
    return {isAfter: isAfterNext, part: isShown(part) ? part : section.boxes.find(isShown) ?? part};
  }, label), isAfter === isAfterNext);
  const versions = make("div", "guide-versions", version("before", "Before", false), version("after", "After", true));
  versions.setAttribute("role", "group");
  versions.setAttribute("aria-label", "Version");
  return [versions, map];
}

let arrowsObserver = null;

function keepArrows(section, look) {
  const map = el("diff").querySelector(".guide-map");
  const layout = mapLayout(section.boxes, section.arrows || []);
  arrowsObserver?.disconnect();
  arrowsObserver = new ResizeObserver(() => {
    if (map.isConnected) drawArrows(map, layout, look.isAfter);
    else arrowsObserver.disconnect();
  });
  arrowsObserver.observe(map);
}

function drawArrows(map, layout, isAfter) {
  const svg = map.querySelector("svg");
  const boxes = new Map(Array.from(map.querySelectorAll(".guide-box"), (box) => [box.dataset.key.slice("part-".length), box]));
  const rows = [];
  for (const [id, {row}] of Object.entries(layout.places)) {
    const box = boxes.get(id);
    const [top, bottom] = [box.offsetTop, box.offsetTop + box.offsetHeight];
    rows[row] = rows[row] ? {top: Math.min(rows[row].top, top), bottom: Math.max(rows[row].bottom, bottom)} : {top, bottom};
  }
  const {paddingLeft, columnGap} = getComputedStyle(map);
  const [edge, gap] = [parseFloat(paddingLeft), parseFloat(columnGap)];
  const width = (map.clientWidth - 2 * edge - (layout.columns - 1) * gap) / layout.columns;
  const laneAt = (lane) => edge + lane * (width + gap) + width / 2;
  const enter = (id, at) => {
    const {offsetLeft: left, offsetWidth: size} = boxes.get(id);
    return layout.places[id].span > 1 ? Math.min(Math.max(at, left + 20), left + size - 20) : left + size / 2;
  };
  svg.setAttribute("viewBox", "0 0 " + map.clientWidth + " " + map.clientHeight);
  svg.replaceChildren(...layout.arrows.filter(({from, to}) => [from, to].every((id) => isInVersion(guidePart(id).kind, isAfter))).map(({from, to, isBack, lanes}) => {
    const kinds = [from, to].map((id) => guidePart(id).kind);
    const down = isBack ? -1 : 1;
    const aside = isBack ? 14 : 0;
    const [near, far] = isBack ? ["top", "bottom"] : ["bottom", "top"];
    const target = boxes.get(to);
    let x = enter(from, lanes.length ? laneAt(lanes[0]) : target.offsetLeft + target.offsetWidth / 2) + aside;
    let y = rows[layout.places[from].row][near];
    let path = "M" + x + " " + y;
    const curve = (nextX, nextY) => {
      const half = (y + nextY) / 2;
      path += "C" + x + " " + half + " " + nextX + " " + half + " " + nextX + " " + nextY;
      [x, y] = [nextX, nextY];
    };
    lanes.forEach((lane, k) => {
      const row = rows[layout.places[from].row + down * (k + 1)];
      curve(laneAt(lane) + (isGapBesideColumn(lane) ? aside / 3 : aside), row[far]);
      y = row[near];
      path += "V" + y;
    });
    const end = rows[layout.places[to].row][far] - 2 * down;
    curve(enter(to, x) + aside, end);
    path += "M" + (x - 5) + " " + (end - 7 * down) + "L" + x + " " + end + "L" + (x + 5) + " " + (end - 7 * down);
    const line = document.createElementNS(SVG, "path");
    line.setAttribute("d", path);
    line.setAttribute("class", (!isAfter ? "same" : kinds.find((kind) => kind === "new" || kind === "removed") ?? "same") + (isBack ? " back" : ""));
    return line;
  }));
}

function sequencePicture(section, look) {
  const {actors, steps} = section;
  const center = (actor) => (actors.indexOf(actor) + 0.5) / actors.length * 100;
  const names = make("div", "guide-actors", ...actors.map((actor) => make("b", "", actor)));
  const lines = actors.map((actor) => {
    const line = make("i", "guide-lifeline");
    line.style.left = center(actor) + "%";
    return line;
  });
  const rows = steps.map((step, index) => {
    const [from, to] = [center(step.from), center(step.to)];
    const middle = (from + to) / 2;
    const half = Math.min(middle, 100 - middle);
    const label = make("span", "guide-label", make("span", "", index + 1 + ". " + step.text));
    label.style.marginLeft = middle - half + "%";
    label.style.width = 2 * half + "%";
    const line = make("i", "guide-message " + (to > from ? "right" : "left"));
    line.style.marginLeft = Math.min(from, to) + "%";
    line.style.width = Math.abs(to - from) + "%";
    const row = guideButton("step-" + index, "guide-step-row" + (index > look.step ? " later" : ""), () => ({step: index, part: step.part}), label, line);
    row.setAttribute("aria-label", "Step " + (index + 1) + ": " + step.from + " to " + step.to + ", " + step.text);
    return pressable(row, index === look.step);
  });
  const walk = (key, label, className, move) => {
    const button = guideButton(key, className, ({step}) => ({step: step + move, part: steps[step + move].part}), label);
    button.disabled = !steps[look.step + move];
    return button;
  };
  return [make("div", "guide-sequence", names, make("div", "guide-steps-body", ...lines, ...rows)),
    make("div", "guide-walk", walk("previous", "Previous step", "", -1), make("span", "", look.step + 1 + " of " + steps.length), walk("next", "Next step", "primary", 1))];
}

function casesPicture(section, look) {
  const chosen = section.cases[look.chosen];
  const states = gateStates(section.gates, chosen);
  const cases = make("div", "guide-cases", ...section.cases.map(({name}, index) =>
    pressable(guideButton("case-" + index, "", () => ({chosen: index, part: caseGate(section, index)}), name), index === look.chosen)));
  const gates = make("ol", "guide-gates", ...section.gates.map((id, index) => make("li", states[index],
    pressable(partButton("gate-" + id, "guide-box", () => ({part: id}), make("b", "", guidePart(id).name), make("small", "", GATE_WORDS[states[index]])), look.part === id))));
  const result = make("div", "guide-result" + (chosen.stops_at === undefined ? "" : " stopped"), make("small", "", "What happens"), make("b", "", chosen.shows));
  if (chosen.note) result.append(make("p", "", chosen.note));
  return [make("h3", "", "Try a case"), cases, gates, result];
}

function reasonsPicture(section, look) {
  const reasons = section.reasons.map(({part, instead, source}, index) => {
    const {name, note} = guidePart(part);
    const from = make("small", source === "guess" ? "guess" : "", SOURCE_WORDS[source]);
    return pressable(partButton("reason-" + index, "guide-reason", () => ({part, key: "reason-" + index}),
      make("b", "", name), make("span", "", note), make("small", "", "Instead of: " + instead), from), look.key === "reason-" + index);
  });
  const knobs = (section.knobs || []).map(({part, name, value}, index) =>
    pressable(partButton("knob-" + index, "guide-knob", () => ({part, key: "knob-" + index}), make("span", "", name), make("b", "", value)), look.key === "knob-" + index));
  return [...reasons, ...(knobs.length ? [make("h3", "", "What you can change"), ...knobs] : [])];
}

function partPane(part, look) {
  const say = look.say == null ? null : part.says[look.say];
  const says = make("ol", "guide-says", ...part.says.map(({text}, index) => {
    const button = clickable("", () => {
      choose(() => ({say: look.say === index ? null : index}));
      el("diff").querySelector(".row.lit")?.scrollIntoView({block: "nearest"});
    }, text);
    button.dataset.key = "say-" + index;
    return make("li", "", pressable(button, look.say === index));
  }));
  return [make("h2", "", part.name), make("p", "", part.note), ...(part.says.length ? [says] : []),
    ...part.code.map((code, index) => snippet(code, say && (say.code === index ? say.lines : [])))];
}

function snippet(code, lit) {
  const file = state.files[code.file_index];
  const side = code.side === "before" ? "old" : "new";
  const rows = snippetRows(file.lines, code).map(({number, text, index}) => {
    const row = index === null ? unchangedRow(file, number, text, side) : makeSideCell(code.file_index, index, side);
    if (lit && number >= lit[0] && number <= lit[1]) row.classList.add("lit");
    return row;
  });
  const place = clickable("guide-place", () => {
    showFile(code.file_index);
    const first = snippetRows(file.lines, code).find(({index}) => index !== null);
    if (first) diffRow(code.file_index, first.index, side)?.scrollIntoView({block: "center"});
  }, file.path + ":" + code.lines[0] + (side === "old" ? guideWords().before : ""));
  place.title = guideWords().place;
  return make("div", "guide-snippet", place, make("div", "rows" + (lit ? " dim" : ""), ...rows));
}

function unchangedRow(file, number, text, side) {
  const code = make("span", "code");
  const tokens = lineTokens(file, number, side);
  if (tokens) code.innerHTML = tokens;
  else code.textContent = text || " ";
  const row = make("div", "row context", make("span", "ln", String(number)), make("span", "sign"), code);
  row.title = guideWords().unchanged;
  return row;
}

const drawnId = (index) => "b" + index;

// Every sign becomes a code, so a label cannot leave its quotes or start Markdown.
const drawnLabel = (text) => '"' + text.replace(/\s+/g, " ").replace(/[^\p{L}\p{M}\p{N} ]/gu, (sign) => "#" + sign.codePointAt(0) + ";") + '"';

function storySource({parts, arrows}, isDown) {
  const at = new Map(parts.map(({id}, index) => [id, index]));
  const boxes = parts.map(({name, kind, code}, index) => drawnId(index) +
    (kind === "question" ? "{" + drawnLabel(name) + "}" : "[" + drawnLabel(name) + "]") + (code.length ? ":::opens" : kind === "missing" ? ":::missing" : ""));
  const lines = arrows.map(({from, to, text}) => {
    const isMissing = [from, to].some((id) => parts[at.get(id)].kind === "missing");
    return drawnId(at.get(from)) + (isMissing ? " -.->" : " -->") + (text ? "|" + drawnLabel(text) + "| " : " ") + drawnId(at.get(to));
  });
  return ["flowchart " + (isDown ? "TB" : "LR"), ...boxes, ...lines].join("\n");
}

function renderStory(host) {
  const {summary, ui, decide, existing, existing_files: files, existing_tests: tests} = state.data.guide;
  const words = guideWords();
  const story = make("article", "", make("h2", "", summary), storyDiagram(), make("div", "story-code"));
  if (ui) story.append(renderGuideScreenshots(ui));
  const foot = [];
  if (decide) foot.push(make("div", "story-decide", make("h3", "", words.decide), make("p", "", decide)));
  if (existing || files.length || tests.length) {
    const old = make("div", "", make("h3", "", words.existing));
    if (existing) old.append(make("p", "", existing));
    if (files.length) old.append(fileList(files, words.files(files.length), files.length <= MAX_OPEN_FILES));
    if (tests.length) old.append(fileList(tests, words.tests(tests.length), false));
    foot.push(old);
  }
  if (foot.length) story.append(make("div", "story-foot", ...foot));
  host.append(story);
  drawStory();
}

function fileList(files, name, isOpen) {
  const list = make("details", "story-files", make("summary", "", name),
    ...files.map((index) => {
      const link = clickable("link", () => showFile(index), state.files[index].path);
      link.title = guideWords().place;
      return link;
    }));
  list.open = isOpen;
  return list;
}

function storyDiagram() {
  const {guide} = state.data;
  const status = make("p", "story-status", guideWords().drawing);
  status.setAttribute("role", "status");
  const frame = diagramFrame({kind: "story", title: guide.summary, source: storySource(guide, isNarrow())}, ({height}) => {
    frame.style.height = height + "px";
    status.hidden = true;
    Object.assign(state.story, {isDrawn: true, height});
    tellBoxes();
  }, () => {
    status.hidden = false;
    status.textContent = guideWords().notDrawn;
    status.after(make("div", "story-list", ...guide.parts.filter(({code}) => code.length).map(({id, name}) => clickable("", () => toggleBox(id), name))));
  }, (box) => {
    const part = guide.parts.find(({code}, index) => code.length && box === drawnId(index));
    if (part) toggleBox(part.id);
  });
  frame.style.height = (state.story.height || 0) + "px";
  Object.assign(state.story, {frame, isDrawn: false, told: ""});
  return make("div", "story-diagram", status, frame);
}

function turnStoryDiagram() {
  if (isStoryView()) el("diff").querySelector(".story-diagram").replaceWith(storyDiagram());
}

function toggleBox(id) { openBox(state.story.open === id ? null : id); }

function openBox(id) {
  state.story.open = id;
  drawStory();
  if (id) el("diff").querySelector(".story-code").scrollIntoView({block: "nearest"});
}

function drawStory() {
  const part = guidePart(state.story.open);
  const start = make("i", "");
  start.hidden = true;
  el("diff").querySelector(".story-code").replaceChildren(...(part
    ? [start, ...part.code.flatMap((code) => [make("p", "story-say", code.text), snippet(code, code.mark)])]
    : [make("p", "story-hint", guideWords().hint)]));
  markThreadedRows();
  paintSelection();
}

function tellBoxes() {
  const {frame, isDrawn, open, told} = state.story;
  if (!isDrawn || !frame.isConnected) return;
  const {parts} = state.data.guide;
  const index = parts.findIndex(({id}) => id === open);
  const asked = Object.fromEntries(parts.map((part, at) => [drawnId(at), questionBadge(threadsOf(part))]).filter(([, badge]) => badge));
  const message = {type: "senpai-diagram-boxes", open: index < 0 ? null : drawnId(index), asked};
  if (JSON.stringify(message) === told) return;
  state.story.told = JSON.stringify(message);
  frame.contentWindow.postMessage(message, "*");
}

function showStoryHead() {
  const {criterion, repositories} = state.data;
  document.body.classList.toggle("story", isStoryView());
  el("review-title").textContent = isStoryView() ? "Diff review" : reviewSummary(criterion);
  el("repo-names").textContent = repositoryNames(isStoryView() ? repositories.map(({root}) => ({root})) : repositories);
}

if (typeof module !== "undefined" && module.exports) module.exports = {mapLayout, snippetRows, gateStates, isInVersion};
