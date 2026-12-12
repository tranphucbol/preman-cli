import { describe, expect, test } from "bun:test";
import { MediaError, gifSize } from "../scripts/media.js";

function header(signature: string, width: number, height: number): Uint8Array {
  const bytes = new Uint8Array(13);
  bytes.set(new TextEncoder().encode(signature));
  const view = new DataView(bytes.buffer);
  view.setUint16(6, width, true);
  view.setUint16(8, height, true);
  return bytes;
}

describe("gifSize", () => {
  test("given a GIF89a header when read then the size is its logical screen", () => {
    expect(gifSize(header("GIF89a", 1440, 900))).toEqual({ width: 1440, height: 900 });
  });

  test("given a PNG when read then it is refused", () => {
    expect(() => gifSize(header("\x89PNG\r\n", 1, 1))).toThrow(MediaError);
  });
});
