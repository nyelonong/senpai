const SEARCH_CHARS = 2;
const SEARCH_PAUSE_MS = 300;
const HITS_FIRST = 4;

function searcher(ask, show) {
  let wanted = "", timer = 0, isRunning = false;
  const run = async () => {
    if (isRunning || !wanted) return;
    const words = wanted;
    isRunning = true;
    const answer = await ask(words).catch(() => null);
    isRunning = false;
    if (words === wanted) show(words, answer);
    else if (!timer) run();
  };
  return words => {
    if (words.trim() === wanted) return;
    wanted = words.trim();
    clearTimeout(timer);
    timer = 0;
    if (wanted) timer = setTimeout(() => { timer = 0; run(); }, SEARCH_PAUSE_MS);
  };
}

function splitAroundWords(text, words) {
  if (!words.length) return [text];
  const longestFirst = [...words].sort((a, b) => b.length - a.length);
  return text.split(new RegExp("(" + longestFirst.map(word => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|") + ")", "giu"));
}

const wordsOf = text => text.split(/\s+/).filter(Boolean);
const withMarks = (text, words) => splitAroundWords(text, words).map((part, i) => i % 2 ? Object.assign(document.createElement("mark"), {textContent: part}) : part);

function hitsNote({hits, total, unsearched}, isAll) {
  const notes = [];
  if (!total) notes.push("No document has these words.");
  if (isAll && total > hits.length) notes.push("These are the first " + hits.length + " of " + total + ". Add a word to find the others.");
  if (unsearched) notes.push(unsearched === 1 ? "1 document is larger than 1 MB or only in iCloud, so its text was not searched."
    : unsearched + " documents are larger than 1 MB or only in iCloud, so their text was not searched.");
  return notes;
}

let sought = null;
let followed = null;

function documentHit(hit, words) {
  const piece = hit.text === null ? [hit.name] : withMarks(hit.text, words);
  const row = listRow({href: "#/" + documentAddress(hit.path), title: hit.title || folder(hit.name), name: hit.path,
    end: age(minutesSince(hit.changed * 1000)), sub: el("span", "", hit.folder + " · ", ...piece)});
  row.addEventListener("click", () => {
    sought = {path: hit.path, words, isNew: true};
    // A document that is open already gets no new address.
    if (route().document === hit.path) refresh();
  });
  return row;
}

function documentPart(text, result, isAll, showAll) {
  const title = el("h2", "", "Documents");
  const say = (className, line) => el("p", className, line);
  if (result?.words !== text) return {title, rows: [], after: [say("hint", "Searching documents…")]};
  const {data} = result;
  if (data.error) return {title, rows: [], after: [say("error", data.error)]};
  const words = wordsOf(text);
  const rows = (isAll ? data.hits : data.hits.slice(0, HITS_FIRST)).map(hit => documentHit(hit, words));
  const label = (data.total > data.hits.length ? data.hits.length + " of " + data.total : "All " + data.total) + " documents with “" + text + "”";
  const all = !isAll && data.total > HITS_FIRST ? button(label, showAll) : null;
  if (all) all.className = "all";
  return {title, rows, after: [...(all ? [all] : []), ...hitsNote(data, isAll).map(line => say("hint", line)),
    ...data.problems.map(line => say("error", capital(line)))]};
}

function markWords(article, words) {
  for (const old of article.querySelectorAll("mark")) old.replaceWith(...old.childNodes);
  article.normalize();
  const mark = inside => {
    const walker = document.createTreeWalker(article, NodeFilter.SHOW_TEXT);
    const texts = [];
    while (walker.nextNode()) {
      const parent = walker.currentNode.parentElement;
      if (parent.closest(inside) && !parent.closest(".diagram")) texts.push(walker.currentNode);
    }
    for (const node of texts) {
      const parts = withMarks(node.data, words);
      if (parts.length > 1) node.replaceWith(...parts);
    }
    return article.querySelector("mark");
  };
  const first = mark(".text") || mark("h1");
  return [...article.querySelectorAll("mark")].find(node => !node.closest("details")) || first;
}

function showSought(open, root) {
  if (!sought) return;
  if (open.document !== sought.path) {
    if (!sought.isNew) sought = null;
    return;
  }
  const article = root.querySelector(".reading");
  if (!article || (!sought.isNew && article === sought.article)) return;
  const first = markWords(article, sought.words);
  if (sought.isNew) {
    first?.closest("details")?.setAttribute("open", "");
    follow(first, "center");
  }
  Object.assign(sought, {isNew: false, article});
}

function follow(node, block) {
  followed = {node, block};
  scrollBackToSought();
}

const scrollBackToSought = () => { if (followed?.node?.isConnected) followed.node.scrollIntoView({block: followed.block}); };
const stopScrollingBack = () => { followed = null; };

if (typeof module !== "undefined" && module.exports) module.exports = {searcher, splitAroundWords, hitsNote};
