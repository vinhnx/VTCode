// Runs in a content world of its own, so the page cannot change what it sees.
// A page can still name an element after a document property, which then hides
// that property here too, so ask the prototype.
const activeElement = Object.getOwnPropertyDescriptor(Document.prototype, "activeElement").get;
let focused = activeElement.call(document);
while (focused) {
  if (focused.shadowRoot && focused.shadowRoot.activeElement) {
    focused = focused.shadowRoot.activeElement;
  } else if (/^i?frame$/i.test(focused.localName)) {
    let inner = null;
    try {
      inner = focused.contentDocument;
    } catch {}
    if (!inner) return "opaque";
    focused = activeElement.call(inner);
  } else {
    break;
  }
}
// These can hold a document of their own.
if (focused && /^(embed|object|fencedframe)$/.test(focused.localName)) return "opaque";
// A closed shadow tree shows only its host, unless this world may look inside.
const probe = document.createElement("div");
probe.attachShadow({ mode: "closed" });
const canHoldTree = /-|^(article|aside|blockquote|div|footer|h[1-6]|header|main|nav|p|section|span)$/;
if (!probe.shadowRoot && focused && !focused.shadowRoot && canHoldTree.test(focused.localName)
  && !focused.isContentEditable) {
  return "opaque";
}
if (!focused || focused === focused.ownerDocument.body || focused === focused.ownerDocument.documentElement) {
  return "none";
}
const isInput = focused.localName === "input";
const isText = focused.localName === "textarea" || focused.isContentEditable || (isInput
  && !["button", "checkbox", "color", "file", "image", "radio", "range", "reset", "submit"].includes(focused.type));
if (!isText) return "other";
const attribute = (name) => focused.getAttribute(name) || "";
const autocomplete = attribute("autocomplete").toLowerCase().split(/\s+/);
if (focused.type === "password"
  || autocomplete.some((token) => /^(one-time-code|current-password|new-password|cc-.+)$/.test(token))
  || (getComputedStyle(focused).webkitTextSecurity || "none") !== "none"
  || (isInput && focused.maxLength === 1)) {
  return "secret";
}
const labels = Array.from(focused.labels || []).map((label) => label.textContent || "");
const described = [attribute("name"), attribute("id"), attribute("placeholder"), attribute("aria-label"), ...labels]
  .join(" ")
  .slice(0, 2000)
  .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
  .replace(/[-_.:[\]]+/g, " ")
  .toLowerCase();
const secret = /\b(passwords?|passwd|pwd|passcode|passphrase|otp|totp|2fa|mfa|pin|cvv2?|cvc2?|csc|ssn|iban)\b|\bone time (code|pass\w*)\b|\b(security|verification|authentication|auth|sms|login) code\b|\b(card|cc|account|routing) ?(number|num|no)\b|\bcardnumber\b/;
return secret.test(described) ? "secret" : "text";
