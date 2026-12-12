import type { MediaSize } from "./site.js";

const GIF_SIGNATURES = ["GIF87a", "GIF89a"];
const SIGNATURE_LENGTH = 6;
/** The logical screen width and height follow the signature, each a little-endian u16. */
const WIDTH_OFFSET = 6;
const HEIGHT_OFFSET = 8;
const HEADER_LENGTH = 10;

export class MediaError extends Error {
  override name = "MediaError";
}

/** A GIF's size from its header, so the sync needs no image library. */
export function gifSize(bytes: Uint8Array): MediaSize {
  const signature = new TextDecoder().decode(bytes.subarray(0, SIGNATURE_LENGTH));
  if (bytes.length < HEADER_LENGTH || !GIF_SIGNATURES.includes(signature)) {
    throw new MediaError(`Not a GIF: the file starts with "${signature}".`);
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  return { width: view.getUint16(WIDTH_OFFSET, true), height: view.getUint16(HEIGHT_OFFSET, true) };
}
