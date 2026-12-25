const PHONE = "phone" in document.documentElement.dataset;
const ACTS = document.documentElement.dataset.phone === "acts";
const CONFIRM_MS = 110000;

class NotSent extends Error {
  constructor(message, status) {
    super(message);
    this.status = status;
  }
}

const toHex = data => Array.from(new Uint8Array(data), byte => byte.toString(16).padStart(2, "0")).join("");
const fromHex = text => Uint8Array.from(text.match(/../g), pair => parseInt(pair, 16));

async function newChallenge(path, body) {
  const answer = await fetch("/phone/challenge", {method: "POST", cache: "no-store"}).catch(() => {
    throw new NotSent("Your computer does not answer, so nothing was sent. Check that it is awake, then try again.", 0);
  });
  const said = await answer.json().catch(() => ({}));
  if (!answer.ok || !said.nonce) throw new NotSent(said.error || "Your computer has a problem, so nothing was sent. Try again.", answer.status);
  const signed = new TextEncoder().encode(said.nonce + "\n" + path + "\n" + body);
  return {passkey: said.passkey, challenge: await crypto.subtle.digest("SHA-256", signed)};
}

let confirming = null;

async function sign(path, body, isInstead) {
  if (confirming && !isInstead) throw new NotSent("Your phone still asks for your face or finger.");
  confirming?.abort();
  const mine = confirming = new AbortController();
  try {
    const {passkey, challenge} = await newChallenge(path, body);
    const {response} = await navigator.credentials.get({signal: mine.signal, publicKey: {
      challenge, userVerification: "required", timeout: CONFIRM_MS,
      allowCredentials: [{type: "public-key", id: fromHex(passkey), transports: ["internal"]}],
    }});
    return [response.authenticatorData, response.clientDataJSON, response.signature].map(toHex).join(".");
  } catch (failure) {
    if (failure instanceof NotSent) throw failure;
    throw new NotSent("Your phone did not confirm that it is you, so nothing was sent. Try again.");
  } finally {
    if (confirming === mine) confirming = null;
  }
}

const deliver = (url, request) => fetch(url, request).catch(() => {
  throw new Error("No answer came back, so this is maybe done. Reload this page and look before you try again.");
});

async function postAction(url, body, options = {}) {
  const request = {method: "POST", cache: "no-store", ...options, body};
  if (!PHONE) return deliver(url, request);
  const proof = await sign(new URL(url, location).pathname, body);
  const answer = await deliver(url, {...request, credentials: "same-origin", headers: {...options.headers, ...lock.header(), "Senpai-Passkey": proof}});
  if (answer.status !== 423) return answer;
  lock.shut();
  throw new NotSent("senpai was locked, so nothing was sent. Try again.");
}
