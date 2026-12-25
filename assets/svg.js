// A few lines of SVG can cost a browser minutes and gigabytes, in more ways than
// a list of bad ones can hold. So only what is known to be cheap is drawn.
const SVG = "image/svg+xml";
const SVG_SPACE = "http://www.w3.org/2000/svg";
const SVG_PARTS = new Set("svg g a defs symbol use title desc path rect circle ellipse line polyline polygon text tspan image linearGradient radialGradient stop marker clipPath style".split(" "));
const CSS_FUNCTIONS = /^(rgba?|hsla?|matrix|translate|scale|rotate|skew[xy]|url)$/i;
const PLAIN_SHEET = /^(?:\s*[\w.#*-]+(?:\s*,\s*[\w.#*-]+)*\s*\{[^{}()@\\]*\})*\s*$/;
const NOT_DRAWN = /^(id|class|role|content|xmlns|on.*|data-.*|aria-.*)$/;
const PHOTO = /^data:image\/(png|jpeg|gif|webp);base64,/;
// Measured in Chrome: each of these limits is about one second of work.
const MAX_LETTERS = 5e6;
const MAX_ELEMENTS = 250000;
const MAX_GRADIENT_WORK = 2e8;
const MAX_DASH_WORK = 6e8;
const MAX_RULE_WORK = 2e7;

function readSvg(text) {
  if (text.split("<").length > 2 * MAX_ELEMENTS) return {why: "too complex to show"};
  const drawing = new DOMParser().parseFromString(text, SVG), root = drawing.documentElement;
  if (drawing.querySelector("parsererror")) return {why: "cannot be shown"};
  // Editors keep their own notes here, and none of them is drawn.
  for (const element of root.querySelectorAll("*")) if (element.namespaceURI !== SVG_SPACE || element.localName === "metadata") element.remove();
  if (root.namespaceURI !== SVG_SPACE || !isPlainSvg([root, ...root.querySelectorAll("*")])) return {why: "too complex to show"};
  // The file can name an encoding or a style sheet before its first element.
  return {blob: new Blob([new XMLSerializer().serializeToString(root)], {type: SVG})};
}

function namesIn(css) {
  if (/\\|--|\/\*|inherit|vector-effect|marker(-mid)?\s*:/i.test(css)) return null;
  const names = [], parts = css.split("(");
  for (let i = 1; i < parts.length; i++) {
    const [called] = parts[i - 1].slice(-12).match(/[\w-]*$/);
    if (!CSS_FUNCTIONS.test(called)) return null;
    if (called.toLowerCase() !== "url") continue;
    const [, name] = /^["']?#([\w.:-]+)["']?\)/.exec(parts[i]) || [];
    if (!name) return null;
    names.push(name);
  }
  return names;
}

function namesOfParts({localName: kind, attributes, parentNode, textContent}) {
  if (!SVG_PARTS.has(kind) || parentNode?.localName === "style") return null;
  if (kind === "style" && (!PLAIN_SHEET.test(textContent) || !namesIn(textContent))) return null;
  const names = [];
  for (const {localName: attribute, value} of attributes) {
    if (NOT_DRAWN.test(attribute) || kind === "a" && attribute === "href") continue;
    if (/^(marker|marker-mid|vector-effect)$/.test(attribute)) return null;
    if (attribute !== "href") {
      const found = namesIn(value);
      if (!found) return null;
      names.push(...found);
    } else if (kind === "image") {
      if (!PHOTO.test(value)) return null;
    } else {
      if (!/^#[\w.:-]+$/.test(value)) return null;
      names.push(value.slice(1));
    }
  }
  return names;
}

function lettersOfElement({localName: kind, attributes, childNodes}) {
  const drawn = [...attributes].filter(({localName}) => !NOT_DRAWN.test(localName) && !(kind === "image" && localName === "href"));
  const texts = [...childNodes].filter(({nodeType}) => nodeType !== 1).map(({data}) => data);
  return [...drawn.map(({value}) => value), ...texts].reduce((sum, {length}) => sum + length, kind === "image" ? 2000 : 20);
}

const numbersIn = text => (text.replace(/#[\w.:-]+/g, "").match(/\d*\.?\d+(?:e[+-]?\d+)?/gi) || []).map(Number);

// How many dashes the longest line of a picture can have.
function dashesIn(elements) {
  let longest = 0, shortest = Infinity;
  const dash = text => { const sum = numbersIn(text).reduce((sum, number) => sum + number, 0); if (sum) shortest = Math.min(shortest, sum); };
  for (const {localName: kind, attributes, textContent} of elements) {
    const values = [...attributes].filter(({localName}) => !NOT_DRAWN.test(localName) && localName !== "href");
    for (const {localName, value} of kind === "style" ? [{localName: "style", value: textContent}] : values) {
      if (localName === "stroke-dasharray") dash(value);
      else for (const number of numbersIn(value)) longest = Math.max(longest, number);
      if (localName === "style") for (const [, dashes] of value.matchAll(/dasharray\s*:([^;}]*)/gi)) dash(dashes);
    }
  }
  return longest / shortest;
}

function sumsOf(numbers) {
  const sums = [0];
  for (const number of numbers) sums.push(sums.at(-1) + number);
  return sums;
}

function isPlainSvg(elements) {
  const places = new Map(elements.map((element, i) => [element, i])), named = new Map(), sizes = elements.map(() => 1);
  for (let i = elements.length - 1; i > 0; i--) sizes[places.get(elements[i].parentNode)] += sizes[i];
  elements.forEach(({id}, i) => { if (id && !named.has(id)) named.set(id, i); });
  const isKind = (i, ...kinds) => kinds.includes(elements[i].localName);
  const isGradient = i => isKind(i, "linearGradient", "radialGradient");
  const letters = elements.map(lettersOfElement), counts = elements.map(() => 1), isCopied = elements.map(() => 0);
  const inside = (sums, i) => sums[i + sizes[i]] - sums[i];
  const lettersUpTo = sumsOf(letters), copies = [];
  let gradientLetters = 0;
  for (const [from, element] of elements.entries()) {
    if (isGradient(from)) gradientLetters += inside(lettersUpTo, from);
    const names = namesOfParts(element);
    if (!names) return false;
    for (const to of names.map(name => named.get(name))) {
      if (to === undefined || isGradient(to)) continue;
      if (!isKind(from, "use") && !isKind(to, "clipPath", "marker")) return false;
      copies.push({from, to});
      isCopied[to] = 1;
      if (!isKind(from, "use")) continue;
      letters[from] += inside(lettersUpTo, to);
      counts[from] += sizes[to];
    }
  }
  const copiedUpTo = sumsOf(isCopied), countsUpTo = sumsOf(counts);
  let end = 0;
  const isInCopied = elements.map((_, i) => i < (end = Math.max(end, isCopied[i] && i + sizes[i])));
  let drawn = sumsOf(letters).at(-1);
  for (const {from, to} of copies) {
    // The parts inside an element take its markers from it.
    if (isInCopied[from] || inside(copiedUpTo, from)) return false;
    if (!isKind(from, "use")) drawn += inside(countsUpTo, from) * inside(lettersUpTo, to);
  }
  const count = countsUpTo.at(-1), rules = elements.reduce((sum, {textContent}, i) => sum + (isKind(i, "style") ? textContent.split("{").length : 0), 0);
  return drawn <= MAX_LETTERS && gradientLetters * count <= MAX_GRADIENT_WORK && rules * count <= MAX_RULE_WORK && dashesIn(elements) * drawn <= MAX_DASH_WORK;
}
