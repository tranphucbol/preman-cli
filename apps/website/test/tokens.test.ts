import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { TokensError, codeThemes, readTokens } from "../scripts/tokens.js";

const TOKENS_CSS = readFileSync(new URL("../src/styles/tokens.css", import.meta.url), "utf8");

describe("readTokens", () => {
  test("given the generated tokens when read then dark is Catppuccin Mocha and light is the app's Catppuccin light", () => {
    const { dark, light } = readTokens(TOKENS_CSS);

    expect(dark["--color-canvas"]).toBe("#1e1e2e");
    expect(light["--color-canvas"]).toBeDefined();
    expect(light["--color-canvas"]).not.toBe(dark["--color-canvas"]);
    expect(Object.keys(light).sort()).toEqual(Object.keys(dark).sort());
  });

  test("given a file without the light block when read then it says to run codegen", () => {
    expect(() => readTokens(":root {\n  --color-canvas: #000;\n}\n")).toThrow(TokensError);
  });
});

describe("codeThemes", () => {
  test("given the generated tokens when made into code themes then each takes its scheme's syntax colours", () => {
    const [dark, light] = codeThemes(TOKENS_CSS);
    const { dark: darkTokens, light: lightTokens } = readTokens(TOKENS_CSS);
    const keyword = (theme: typeof dark) =>
      theme.tokenColors.find((rule) => rule.scope.includes("keyword"))?.settings.foreground;

    expect([dark.type, light.type]).toEqual(["dark", "light"]);
    expect(dark.colors["editor.background"]).toBe(darkTokens["--color-panel"]);
    expect(keyword(dark)).toBe(darkTokens["--syntax-keyword"]);
    expect(keyword(light)).toBe(lightTokens["--syntax-keyword"]);
  });
});
