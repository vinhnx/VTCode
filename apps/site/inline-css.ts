/**
 * Puts the built style sheet inside dist/index.html, so the first paint needs one request instead of two.
 * Its relative URLs keep working because both files sit in the same folder.
 */
import { unlink } from "node:fs/promises";

const dist = new URL("./dist/", import.meta.url);
const page = Bun.file(new URL("index.html", dist));
const html = await page.text();
const links = [...html.matchAll(/<link rel="stylesheet"[^>]*href="\.\/([^"]+\.css)"[^>]*>/g)];
const [link] = links;
if (links.length !== 1 || !link?.[1]) throw new Error(`Expected one style sheet in dist/index.html, found ${links.length}.`);

const sheet = new URL(link[1], dist);
const css = (await Bun.file(sheet).text()).trim();
if (/<\/style/i.test(css)) throw new Error("The style sheet would close its own <style> element.");

// A function, because "$" in the style sheet must not act as a replacement pattern.
await Bun.write(page, html.replace(link[0], () => `<style>${css}</style>`));
await unlink(sheet);
