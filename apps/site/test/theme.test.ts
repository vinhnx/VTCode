import { expect, test } from "bun:test";

const read = (path: string): Promise<string> => Bun.file(new URL(path, import.meta.url)).text();
const registry = await read("../../../crates/codegen/vtcode-ui/src/theme/registry/curated.rs");
const page = await read("../styles/site.css");
const desk = await read("../styles/desk.css");
const term = await read("../styles/term.css");
const windows = await read("../styles/window.css");

const token = (css: string, name: string): string => {
  const value = css.match(new RegExp(`--${name}: (#[0-9a-f]{6});`))?.[1];
  if (!value) throw new Error(`No --${name}`);
  return value;
};

/** One colour of a VT Code theme, as `#rrggbb`. */
const palette = (id: string, field: string): string => {
  const start = registry.indexOf(`id: "${id}"`);
  if (start < 0) throw new Error(`No theme ${id}`);
  const channels = registry.slice(start).match(new RegExp(`${field}: RgbColor\\(0x(..), 0x(..), 0x(..)\\)`));
  if (!channels) throw new Error(`${id} has no ${field}`);
  return `#${channels.slice(1).join("")}`.toLowerCase();
};

const luminance = (hex: string): number => {
  const [r = 0, g = 0, b = 0] = [1, 3, 5].map((at) => {
    const channel = Number.parseInt(hex.slice(at, at + 2), 16) / 255;
    return channel <= 0.03928 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a: string, b: string): number => {
  const [dark = 0, light = 0] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (light + 0.05) / (dark + 0.05);
};

test("both windows wear Noir, the theme the Mac app starts with, and everything wears the Ciapre accent", async () => {
  const app = await read("../../../crates/codegen/vtcode-desktop/src/desktop/themes/mod.rs");
  expect(app).toContain("DEFAULT_THEME_ID: &str = ThemeId::NOIR");
  for (const css of [page, desk, term]) {
    expect(token(css, "ink")).toBe(palette("noir", "foreground"));
    expect(token(css, "accent")).toBe(palette("ciapre-dark", "primary_accent"));
  }
  for (const css of [desk, term]) expect(token(css, "ground")).toBe(palette("noir", "background"));
  // Each surface is a visible step lighter than the one it sits on, from the windows up.
  const steps = [token(desk, "ground"), ...["ground", "panel", "raised"].map((name) => token(page, name))];
  steps.slice(1).forEach((step, index) => expect(contrast(step, steps[index] ?? "")).toBeGreaterThan(1.03));
  expect(await read("../index.html")).toContain(`name="theme-color" content="${token(page, "ground")}"`);
});

test("text is readable on every surface it sits on", () => {
  expect(contrast("#000000", "#ffffff")).toBeCloseTo(21);
  for (const text of ["ink", "quiet", "accent", "alert"]) {
    for (const surface of ["ground", "panel", "raised"]) {
      expect(contrast(token(page, text), token(page, surface)), `${text} on ${surface}`).toBeGreaterThanOrEqual(4.5);
    }
  }
  expect(contrast(token(page, "ground"), token(page, "accent"))).toBeGreaterThanOrEqual(4.5);
  // The highlighted row of a prompt is the lightest terminal surface: --raised under a 7% white wash.
  expect(contrast(token(term, "quiet"), "#232324")).toBeGreaterThanOrEqual(4.5);
  for (const css of [term, desk]) {
    for (const text of ["ink", "quiet", "accent", "alert", "detail"]) {
      expect(contrast(token(css, text), token(css, "ground")), text).toBeGreaterThanOrEqual(4.5);
    }
  }
});

test("the logo is drawn in the Ciapre accent", async () => {
  const logo = await read("../../../resources/icons/vtcode-logo.svg");
  const colour = logo.match(/stroke="(#[0-9a-f]{6})"/)?.[1] ?? "";
  expect(colour).toBe(palette("ciapre-dark", "primary_accent"));
});

test("the share card wears Ciapre Dark", async () => {
  const card = await read("../social.html");
  expect(token(card, "ground")).toBe(palette("ciapre-dark", "background"));
  expect(token(card, "ink")).toBe(palette("ciapre-dark", "foreground"));
  // Large text needs 3:1.
  expect(contrast(token(card, "quiet"), token(card, "ground"))).toBeGreaterThanOrEqual(3);
});

test("only the page sizes the windows, so the transcript cannot stretch them", () => {
  // The build and the dev server load the style sheets in different orders, so a second size could win in one of them.
  expect(page).toMatch(/\.win \{ flex: none; height: /);
  for (const css of [windows, desk, term]) {
    const rules = [...css.replace(/\/\*.*?\*\//gs, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)]
      .filter(([, selectors = ""]) => selectors.split(",").some((one) => /\.(?:win|desk|term)$/.test(one.trim())));
    expect(rules.length).toBeGreaterThan(0);
    for (const [rule, , declarations] of rules) {
      expect(declarations, rule).not.toMatch(/(?:^|[\s;])(?:flex|flex-grow|flex-basis|height|min-height|max-height):/);
    }
  }
});
