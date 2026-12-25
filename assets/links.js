const TARGETS_AT_ONCE = 200;
const MAX_TARGETS = 2000;
const WAIT_FOR_LINKS = 150;
const NOT_FOUND = "not found";
const NOT_A_DOCUMENT = "not a document";
const TOO_LARGE = "larger than 10 MB";
const TOO_MANY = "too many links";
const WHY_NO_IMAGE = {403: "only on your computer", 413: TOO_LARGE};

const WIKILINK = /(!?)\[\[([^[\]\n]+)\]\]/y;

let documentMarkdown = null;

function markdownOfDocuments() {
  if (documentMarkdown) return documentMarkdown;
  const reader = markdownit({html: false, linkify: true});
  const place = (item, env) => '<i data-at="' + (env.places.push(item) - 1) + '"></i>';
  reader.inline.ruler.before("link", "wikilink", wikilink);
  reader.renderer.rules.fence = md.renderer.rules.fence;
  reader.renderer.rules.wikilink = (tokens, i, options, env) => place({wiki: tokens[i].meta}, env);
  reader.renderer.rules.image = (tokens, i, options, env) => place({source: tokens[i].attrGet("src"), alt: textOfTokens(tokens[i].children)}, env);
  return documentMarkdown = reader;
}

function wikilink(state, isSilent) {
  WIKILINK.lastIndex = state.pos;
  const [whole, mark, inside] = WIKILINK.exec(state.src) || [];
  const end = state.pos + whole?.length;
  if (!whole || end > state.posMax) return false;
  // Markdown reads [[1]](address) as a link with the text [1].
  if (state.src[end] === "(") return false;
  const [address, ...names] = inside.split("|");
  if (!address.trim()) return false;
  if (!isSilent) {
    const [target, ...headings] = address.split("#").map(part => part.trim());
    state.push("wikilink", "", 0).meta = {isShown: mark === "!", target, heading: headings.join("#"), name: names.join("|").trim()};
  }
  state.pos = end;
  return true;
}

const widthIn = ({isShown, name}) => isShown && /^\d{1,4}(x\d+)?$/.test(name) ? parseInt(name, 10) : 0;
const wikiText = wiki => !widthIn(wiki) && wiki.name || [wiki.target, ...wiki.heading.split("#")].filter(Boolean).join(" > ");

function textOfTokens(tokens) {
  return tokens.map(token => {
    if (token.type === "wikilink") return wikiText(token.meta);
    if (token.type === "image") return textOfTokens(token.children);
    return token.type.endsWith("break") ? " " : token.content;
  }).join("");
}

function targetOf(address) {
  // A browser reads "/\shop.example" as an address outside too.
  if (/^[a-z][a-z0-9+.-]*:/i.test(address) || /^[/\\]{2}/.test(address)) {
    try {
      const url = new URL(/^[/\\]/.test(address) ? "https:" + address : address);
      return /^https?:$/.test(url.protocol) ? {outside: url.href} : {};
    } catch { return {}; }
  }
  const [path, ...headings] = address.split("#");
  return {path: path.replace(/\?.*/s, ""), heading: decoded(headings.join("#"))};
}

const slugOf = text => text.trim().toLowerCase().replace(/[^\p{L}\p{M}\p{N}\p{Pc} -]/gu, "").replaceAll(" ", "-");
const lettersOf = text => text.normalize("NFC").toLowerCase().replace(/[^\p{L}\p{M}\p{N}]/gu, "");

function readHeadings(tokens) {
  const headings = [], used = new Map();
  tokens.forEach((token, i) => {
    if (token.type !== "heading_open") return;
    const text = textOfTokens(tokens[i + 1].children), slug = slugOf(text), before = used.get(slug) || 0;
    used.set(slug, before + 1);
    token.attrSet("data-heading", String(headings.length));
    headings.push({slug: before ? slug + "-" + before : slug, letters: lettersOf(text)});
  });
  return headings;
}

// A Markdown link names a heading as GitHub does. A wikilink names its text,
// sometimes after the text of the headings above it.
function findHeading(headings, asked) {
  const exact = headings.findIndex(({slug}) => slug === asked.toLowerCase());
  if (exact >= 0) return exact;
  let at = -1;
  for (const letters of asked.split("#").map(lettersOf)) {
    at = headings.findIndex((heading, i) => i > at && letters && heading.letters === letters);
    if (at < 0) break;
  }
  return at;
}

function targetsIn(tokens, asked = {path: new Set(), note: new Set()}) {
  for (const {type, children, attrs, meta} of tokens) {
    if (type === "wikilink" && meta.target) asked.note.add(meta.target);
    const address = Object.fromEntries(attrs || []);
    const {path} = type === "link_open" ? targetOf(address.href) : type === "image" ? targetOf(address.src) : {};
    if (path) asked.path.add(path);
    if (children) targetsIn(children, asked);
  }
  return asked;
}

const pathAddress = path => path.split("/").map(encodeURIComponent).join("/");
const documentLink = (path, heading) => "#/" + documentAddress(path) + (heading ? "#" + encodeURIComponent(heading) : "");

function questionsFor(asked, env) {
  const all = Object.entries(asked).flatMap(([kind, targets]) => [...targets].map(target => ({kind, target})));
  for (const {kind, target} of all.splice(MAX_TARGETS)) env.found[kind].set(target, {why: TOO_MANY});
  // A disk can keep é as one letter or as two, and the text can have the other.
  const spellings = ({kind, target}) => kind === "note" ? [...new Set([target, target.normalize("NFC"), target.normalize("NFD")])] : [target];
  return all.flatMap(question => spellings(question).map((name, i, names) => ({...question, name, isLast: i === names.length - 1})));
}

async function findTargets(env, questions, isWanted) {
  for (let at = 0; at < questions.length; at += TARGETS_AT_ONCE) {
    if (!isWanted()) return false;
    const some = questions.slice(at, at + TARGETS_AT_ONCE);
    const {status, body} = await ask("links" + pathAddress(env.document) + "?" + some.map(({kind, name}) => kind + "=" + encodeURIComponent(name)).join("&"));
    if (status !== 200) {
      env.refusedAt = Date.now();
      return false;
    }
    const {paths, notes} = JSON.parse(body), files = {path: new Map(Object.entries(paths)), note: new Map(Object.entries(notes))};
    for (const {kind, target, name, isLast} of some) {
      const known = env.found[kind].get(target), file = files[kind].get(name);
      if (!known && (file || isLast)) env.found[kind].set(target, file || {why: NOT_FOUND, isMissing: true});
    }
    placeWaiting(env);
  }
  return true;
}

function readLinks(document, file, isWanted) {
  const {properties, text} = splitProperties(file.text);
  const env = {document, path: file.path, found: {path: new Map(), note: new Map()}, waiting: []};
  const tokens = markdownOfDocuments().parse(text, env);
  env.headings = readHeadings(tokens);
  const reading = {properties, tokens, env, key: "", isStopped: false, failure: null};
  const stop = failure => Object.assign(reading, {isStopped: true, failure});
  reading.done = findTargets(env, questionsFor(targetsIn(tokens), env), isWanted).then(isWhole => {
    if (!isWhole) stop(null);
    reading.key = JSON.stringify([...env.found.path, ...env.found.note]);
  }, stop);
  return reading;
}

function placeInAddress() {
  const {place, document} = route();
  return place + " " + (document || "");
}

async function readingOf(answer, document, file, drawn) {
  const {isStopped, env} = answer.reading || {isStopped: true};
  if (isStopped && !(env?.refusedAt && !isStale({at: env.refusedAt}))) {
    const here = placeInAddress();
    answer.reading = readLinks(document, file, () => placeInAddress() === here);
  }
  const {reading} = answer;
  if (reading === drawn) return reading;
  await Promise.race([reading.done, ...(drawn ? [] : [new Promise(go => setTimeout(go, WAIT_FOR_LINKS))])]);
  if (drawn && reading.failure) throw reading.failure;
  return drawn && reading.isStopped ? drawn : reading;
}

function hasOtherLinks(drawn, now) {
  return now !== drawn && !(now?.key && now.key === drawn?.key);
}

function lost(why, ...children) {
  const node = el("span", "lost", ...children);
  node.dataset.why = why;
  return node;
}

function placeWhenKnown(env, kind, target, place, children = []) {
  const node = place(children);
  if (target && !env.found[kind].has(target)) env.waiting.push({node, kind, target, place});
  return node;
}

function placeWaiting(env) {
  env.waiting = env.waiting.filter(({node, kind, target, place}) => {
    if (!env.found[kind].has(target)) return true;
    node.replaceWith(place([...node.childNodes]));
    return false;
  });
  scrollBackToSought();
}

function placeLink({outside: address, path, heading}, kind, env, children) {
  if (address) return outside(link("", address, ...children));
  return placeWhenKnown(env, kind, path, children => linkTo(path, heading, kind, env, children), children);
}

function maybeLink(...children) {
  const node = el("span", "", ...children);
  node.dataset.link = "";
  return node;
}

function linkTo(path, heading, kind, env, children) {
  const file = env.found[kind].get(path);
  const isHere = path === "" || file?.path === env.path;
  if (isHere && heading) return findHeading(env.headings, heading) < 0 ? lost(NOT_FOUND, ...children) : link("", documentLink(env.document, heading), ...children);
  if (!path) return el("span", "", ...children);
  if (!file) return maybeLink(...children);
  if (file.path && !file.isImage) return link("", documentLink(file.path, heading), ...children);
  const isOther = file.isImage || file.isMissing && kind === "path" && !isMarkdown(path);
  return lost(isOther ? NOT_A_DOCUMENT : file.why, ...children);
}

function placeImage({outside: address, path}, kind, env, name, width = 0) {
  if (address) return el("span", "picture", name ? name + ": " : "", outside(link("", address, address)));
  return placeWhenKnown(env, kind, path, () => imageAt(path, kind, env, name, width));
}

function imageAt(path, kind, env, name, width) {
  const file = path ? env.found[kind].get(path) : {why: "not shown"};
  const shownName = name || folder(decoded(path || "Image")), fileName = path ? folder(decoded(path)) : shownName;
  if (!file) return el("span", "picture", fileName);
  if (file.isImage && !file.isLarge) return pictureBox(file, shownName, width);
  const node = lost(file.isLarge ? TOO_LARGE : file.why || NOT_FOUND, fileName);
  node.classList.add("picture");
  return node;
}

function placeWiki(wiki, env) {
  const {isShown, target, heading} = wiki;
  const isImage = /\.(png|jpe?g|gif|webp|svg)$/i.test(target);
  if (isShown && isImage) return placeImage({path: target}, "note", env, widthIn(wiki) ? "" : wiki.name, widthIn(wiki));
  return placeLink({path: target, heading}, "note", env, [wikiText(wiki)]);
}

function documentText(tokens, env) {
  const node = el("div", "text"), reader = markdownOfDocuments();
  env.places = [];
  node.innerHTML = reader.renderer.render(tokens, reader.options, env);
  for (const anchor of node.querySelectorAll("a")) {
    const address = anchor.getAttribute("href");
    // The name of a file such as notes.md looks like an address to the reader of links.
    const isName = address === "http://" + anchor.textContent && isMarkdown(address);
    anchor.replaceWith(isName ? anchor.textContent : placeLink(targetOf(address), "path", env, [...anchor.childNodes]));
  }
  for (const place of node.querySelectorAll("[data-at]")) {
    const {wiki, source, alt} = env.places[place.dataset.at];
    const isInLink = place.closest("a, [data-link]"), target = wiki ? {} : targetOf(source);
    if (isInLink && (wiki || target.outside)) place.replaceWith(wiki ? wikiText(wiki) : alt || target.outside);
    else place.replaceWith(wiki ? placeWiki(wiki, env) : placeImage(target, "path", env, alt));
  }
  return node;
}

function titleOf(node) {
  for (const picture of node.querySelectorAll(".picture")) picture.remove();
  return node.textContent.trim();
}

const pictures = new WeakMap();
let nearPicture = null;

function pictureBox(file, name, wanted) {
  const {path, width, height} = file;
  const box = el("span", "picture waits");
  if (width) {
    box.style.width = (wanted || width) + "px";
    box.style.aspectRatio = width + "/" + height;
  }
  // An SVG can have a shape without a size, and is then as wide as nothing.
  pictures.set(box, {file, name, wanted, width: wanted || (/\.svg$/i.test(path) ? width : 0)});
  nearPicture ||= new IntersectionObserver(seen => {
    for (const {isIntersecting, target} of seen) {
      if (!isIntersecting) continue;
      nearPicture.unobserve(target);
      showPicture(target, pictures.get(target));
    }
  }, {root: detail, rootMargin: "600px"});
  nearPicture.observe(box);
  return box;
}

const dataAddress = blob => new Promise((resolve, reject) => {
  const reader = new FileReader();
  reader.addEventListener("load", () => resolve(reader.result));
  reader.addEventListener("error", reject);
  reader.readAsDataURL(blob);
});

async function showPicture(box, {file, name, wanted, width}) {
  const {path} = file;
  const image = el("img");
  image.alt = name;
  if (width) image.width = width;
  const say = why => {
    box.className = "picture";
    box.removeAttribute("style");
    box.replaceChildren(lost(why, folder(path)));
  };
  let address;
  try {
    const answer = await readData(BASE + "api/images" + pathAddress(path));
    if (!answer.ok) return say(WHY_NO_IMAGE[answer.status] || "cannot be shown");
    const blob = await answer.blob();
    const drawing = blob.type === SVG ? readSvg(await blob.text()) : {blob};
    if (drawing.why) return say(drawing.why);
    address = await dataAddress(drawing.blob);
  } catch {
    say("not loaded");
    return box.append(" ", button("Try again", () => box.replaceWith(pictureBox(file, name, wanted))));
  }
  try {
    await new Promise((resolve, reject) => {
      image.addEventListener("load", resolve);
      image.addEventListener("error", reject);
      image.src = address;
    });
  } catch {
    return say("cannot be shown");
  }
  box.replaceChildren(image);
  box.className = "picture";
  box.removeAttribute("style");
  scrollBackToSought();
}

document.addEventListener("click", event => {
  const to = event.target.closest?.('.reading a[href^="#/documents/"]');
  if (!to || event.metaKey || event.ctrlKey || event.shiftKey) return;
  event.preventDefault();
  if (to.hash === location.hash) return showHeading(route().heading);
  history.pushState({from: titleOfAddress()}, "", to.hash);
  if (route().document === documentShown) showPlace(route());
  dispatchEvent(new HashChangeEvent("hashchange"));
});

const titles = new Map();

let documentShown = null;

function titleOfAddress() {
  const {document} = route();
  if (shown.key === location.hash || document && document === documentShown) return app.querySelector("h1").textContent;
  return document ? titles.get(document) || folder(document).replace(/\.[^.]*$/, "") : "";
}

function backFromDocument() {
  const from = history.state?.from;
  const back = link("back", "#/documents", "‹ " + (from || "Documents"));
  if (from) back.addEventListener("click", event => {
    event.preventDefault();
    history.back();
  });
  return back;
}

let headingsShown = [];

function showHeading(asked) {
  const at = asked ? findHeading(headingsShown, asked) : -1;
  if (at < 0) return;
  const node = app.querySelector('[data-heading="' + at + '"]');
  const isTitleOfPage = !node;
  if (isTitleOfPage) detail.scrollTop = 0;
  else follow(node, "start");
}

// One document can be in the history more than once, each time at another place.
const tops = new Map();
let visit = null;

document.addEventListener("scroll", event => {
  if (visit && event.target === detail) tops.set(visit, detail.scrollTop);
}, {capture: true, passive: true});

function showPlace({document, heading}) {
  visit = null;
  stopScrollingBack();
  documentShown = document;
  if (!document) return;
  const title = app.querySelector("h1")?.textContent;
  if (title) titles.set(document, title);
  app.querySelector(".back")?.replaceWith(backFromDocument());
  const known = history.state?.visit;
  visit = known || Math.random();
  if (!known) history.replaceState({...history.state, visit}, "");
  if (tops.has(visit)) detail.scrollTop = tops.get(visit);
  else showHeading(heading);
  tops.set(visit, detail.scrollTop);
}

addEventListener("hashchange", () => {
  if (route().place !== "documents") documentShown = visit = null;
});

// Two steps back can lead to the same address, and then nothing else tells it.
addEventListener("popstate", () => {
  const here = route();
  if (here.document && here.document === documentShown && history.state?.visit !== visit) showPlace(here);
});
