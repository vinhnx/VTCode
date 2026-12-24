import { expect, test } from "bun:test";
import { flash } from "../src/flash";

function label(text: string) {
  const classes = new Set<string>();
  const classList = { add: (name: string) => classes.add(name), remove: (name: string) => classes.delete(name) };
  return { node: { textContent: text, classList } as unknown as Element, classes };
}

test("a second press keeps the message up and still restores the first label", async () => {
  const { node, classes } = label("Copy");
  flash(node, "Copied", { length: 40 });
  await Bun.sleep(25);
  flash(node, "Copied", { length: 40 });
  await Bun.sleep(25);
  expect([node.textContent, classes.has("flash")]).toEqual(["Copied", true]);
  await Bun.sleep(40);
  expect([node.textContent, classes.has("flash")]).toEqual(["Copy", false]);
});

test("the clean-up runs once, when the last message ends", async () => {
  const { node } = label("Copy");
  let ended = 0;
  const done = () => { ended += 1; };
  flash(node, "Copied", { length: 40, done });
  await Bun.sleep(25);
  flash(node, "Copied", { length: 40, done });
  await Bun.sleep(25);
  expect(ended).toBe(0);
  await Bun.sleep(40);
  expect(ended).toBe(1);
});
