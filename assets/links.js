const TARGETS_AT_ONCE = 200;
const MAX_TARGETS = 2000;
const WAIT_FOR_LINKS = 150;
const MAX_DRAWN = 100000;
const MAX_GRADIENT_PARTS = 2000;
const SVG = "image/svg+xml";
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
    if (status !== 200) return true;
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

// The text does not wait for a slow answer. A quick one is worth a short wait,
// because the images then have their room from the start.
async function readingOf(answer, document, file, isShown) {
  if (answer.reading && !answer.reading.isStopped) return answer.reading;
  const reading = answer.reading = readLinks(document, file, () => route().document === document);
  await Promise.race([reading.done, ...(isShown ? [] : [new Promise(go => setTimeout(go, WAIT_FOR_LINKS))])]);
  if (isShown && reading.failure) throw reading.failure;
  return reading;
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

function linkTo(path, heading, kind, env, children) {
  const file = env.found[kind].get(path);
  const isHere = path === "" || file?.path === env.path;
  if (isHere && heading) return findHeading(env.headings, heading) < 0 ? lost(NOT_FOUND, ...children) : link("", documentLink(env.document, heading), ...children);
  if (!path || !file) return el("span", "", ...children);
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
    const isInLink = place.closest("a"), target = wiki ? {} : targetOf(source);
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

const CSS_ADDRESS = /url\(\s*(?:"([^"]*)|'([^']*)|([^)"'\s]*))/gi;
const withoutEscapes = css => css.replace(/\\([0-9a-f]{1,6})\s?|\\/gi, (whole, code) => code ? String.fromCodePoint(Math.min(parseInt(code, 16), 0x10ffff)) : "");

// The names of the parts that an element draws again, or null when that cannot
// be said for sure.
function partsDrawnBy(element) {
  const {localName, attributes, textContent} = element, isSheet = localName === "style";
  const values = isSheet ? [{localName: "", value: textContent}] : [...attributes];
  const isAnimation = /^(animate|set)/i.test(localName);
  const names = [];
  for (const {localName: attribute, value} of values) {
    const plain = value.includes("\\") ? withoutEscapes(value) : value;
    const addresses = [...plain.matchAll(CSS_ADDRESS)].map(found => found[1] ?? found[2] ?? found[3]);
    if (/data:[^,]*(svg|css)/i.test(plain.replace(/\s/g, ""))) return null;
    if (addresses.length && (isAnimation || plain !== value || /--[^;]*url\(/i.test(plain))) return null;
    if (isAnimation && /href/i.test(value)) return null;
    if (attribute === "href" && !isAnimation && localName !== "a") addresses.push(value);
    names.push(...addresses.filter(address => address.includes("#")).map(address => decoded(address.slice(address.indexOf("#") + 1).trim())));
  }
  return names;
}

// A few lines of SVG can draw a part of a part of a part a billion times. So a
// part that is drawn again may hold no other such part, and all copies count.
function drawsTooMuch(elements) {
  const places = new Map(elements.map((element, i) => [element, i])), named = new Map(), sizes = elements.map(() => 1);
  for (let i = elements.length - 1; i > 0; i--) sizes[places.get(elements[i].parentNode)] += sizes[i];
  elements.forEach(({id}, i) => { if (id && !named.has(id)) named.set(id, i); });
  const isGradient = i => /gradient$/i.test(elements[i].localName);
  const hasFewGradients = elements.reduce((sum, _, i) => sum + (isGradient(i) ? sizes[i] : 0), 0) <= MAX_GRADIENT_PARTS;
  const copies = [];
  for (const [from, element] of elements.entries()) {
    const names = partsDrawnBy(element);
    if (!names) return true;
    const parts = names.map(name => named.get(name)).filter(to => to !== undefined && !(hasFewGradients && isGradient(to)));
    if (parts.length && element.localName === "style") return true;
    copies.push(...parts.map(to => ({from, to})));
  }
  const isCopied = elements.map(() => 0), weights = elements.map(() => 1);
  for (const {from, to} of copies) {
    isCopied[to] = 1;
    if (elements[from].localName === "use") weights[from] += sizes[to];
  }
  const copiedUpTo = sumsOf(isCopied), drawnUpTo = sumsOf(weights);
  const inside = (sums, i) => sums[i + sizes[i]] - sums[i];
  let end = 0;
  const isInCopied = elements.map((_, i) => i < (end = Math.max(end, isCopied[i] && i + sizes[i])));
  let drawn = drawnUpTo.at(-1);
  for (const {from, to} of copies) {
    // The parts inside an element can take its fill and its markers from it.
    if (isInCopied[from] || inside(copiedUpTo, from)) return true;
    if (elements[from].localName !== "use") drawn += inside(drawnUpTo, from) * sizes[to];
  }
  return drawn > MAX_DRAWN;
}

function sumsOf(numbers) {
  const sums = [0];
  for (const number of numbers) sums.push(sums.at(-1) + number);
  return sums;
}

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
    const drawing = blob.type === SVG ? new DOMParser().parseFromString(await blob.text(), SVG) : null;
    if (drawing?.querySelector("parsererror")) return say("cannot be shown");
    if (drawing && drawsTooMuch([...drawing.querySelectorAll("*")])) return say("too complex to show");
    // Only what was checked goes on: not the encoding or a style sheet that the file names before it.
    address = await dataAddress(drawing ? new Blob([new XMLSerializer().serializeToString(drawing.documentElement)], {type: SVG}) : blob);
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
  // The address can be ahead of the page, so the entry says itself what is before it.
  history.pushState({from: titleOfAddress()}, "", to.hash);
  dispatchEvent(new HashChangeEvent("hashchange"));
});

const titles = new Map();

function titleOfAddress() {
  const {document} = route();
  return titles.get(document) || folder(document).replace(/\.[^.]*$/, "");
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
