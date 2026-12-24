import { expect, test } from "bun:test";
import { flash } from "../src/flash";

function label(text: string) {
  const classes = new Set<string>();
  const classList = { add: (name: string) => classes.add(name), remove: (name: string) => classes.delete(name) };
  return { node: { textContent: text, classList } as unknown as Element, classes };
}

test("a second press keeps the message up and still restores the first label", async () => {
  const { node, classes } = label("Copy");
  flash(node, "Copied", 40);
  await Bun.sleep(25);
  flash(node, "Copied", 40);
  await Bun.sleep(25);
  expect([node.textContent, classes.has("flash")]).toEqual(["Copied", true]);
  await Bun.sleep(40);
  expect([node.textContent, classes.has("flash")]).toEqual(["Copy", false]);
});
