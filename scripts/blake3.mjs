// Minimal pure-JavaScript BLAKE3 (unkeyed hash mode) for script-side integrity checks.
// Implements the spec at https://github.com/BLAKE3-team/BLAKE3-specs (default hash mode,
// 32-byte output), including chunk/tree hashing and the root output transformation.

const IV = new Uint32Array([
  0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
  0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
]);

const MSG_PERMUTATION = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];

const CHUNK_START = 1;
const CHUNK_END = 2;
const PARENT = 4;
const ROOT = 8;

function rotr(x, n) {
  return ((x >>> n) | (x << (32 - n))) >>> 0;
}

function g(s, a, b, c, d, mx, my) {
  s[a] = (s[a] + s[b] + mx) >>> 0;
  s[d] = rotr((s[d] ^ s[a]) >>> 0, 16);
  s[c] = (s[c] + s[d]) >>> 0;
  s[b] = rotr((s[b] ^ s[c]) >>> 0, 12);
  s[a] = (s[a] + s[b] + my) >>> 0;
  s[d] = rotr((s[d] ^ s[a]) >>> 0, 8);
  s[c] = (s[c] + s[d]) >>> 0;
  s[b] = rotr((s[b] ^ s[c]) >>> 0, 7);
}

function round(s, m) {
  g(s, 0, 4, 8, 12, m[0], m[1]);
  g(s, 1, 5, 9, 13, m[2], m[3]);
  g(s, 2, 6, 10, 14, m[4], m[5]);
  g(s, 3, 7, 11, 15, m[6], m[7]);
  g(s, 0, 5, 10, 15, m[8], m[9]);
  g(s, 1, 6, 11, 12, m[10], m[11]);
  g(s, 2, 7, 8, 13, m[12], m[13]);
  g(s, 3, 4, 9, 14, m[14], m[15]);
}

function permute(m) {
  const next = new Uint32Array(16);
  for (let i = 0; i < 16; i++) next[i] = m[MSG_PERMUTATION[i]];
  return next;
}

function compress(cv, blockWords, counterLo, blockLen, flags) {
  const s = new Uint32Array(16);
  s[0] = cv[0];
  s[1] = cv[1];
  s[2] = cv[2];
  s[3] = cv[3];
  s[4] = cv[4];
  s[5] = cv[5];
  s[6] = cv[6];
  s[7] = cv[7];
  s[8] = IV[0];
  s[9] = IV[1];
  s[10] = IV[2];
  s[11] = IV[3];
  s[12] = counterLo >>> 0;
  s[13] = 0;
  s[14] = blockLen >>> 0;
  s[15] = flags >>> 0;

  let m = blockWords.slice();
  for (let r = 0; r < 7; r++) {
    round(s, m);
    if (r < 6) m = permute(m);
  }

  const out = new Uint32Array(16);
  for (let i = 0; i < 8; i++) {
    out[i] = (s[i] ^ s[i + 8]) >>> 0;
    out[i + 8] = (s[i + 8] ^ cv[i]) >>> 0;
  }
  return out;
}

function loadBlock(bytes, offset, len) {
  const words = new Uint32Array(16);
  for (let i = 0; i < 16; i++) {
    const base = offset + i * 4;
    let word = 0;
    for (let j = 0; j < 4; j++) {
      if (i * 4 + j < len && base + j < bytes.length) {
        word |= bytes[base + j] << (8 * j);
      }
    }
    words[i] = word >>> 0;
  }
  return words;
}

// Computes the Output struct for the final block of one chunk.
function chunkOutput(chunkBytes, chunkCounter) {
  const blocks = Math.max(1, Math.ceil(chunkBytes.length / 64));
  let cv = IV;
  for (let blockIndex = 0; blockIndex < blocks; blockIndex++) {
    const offset = blockIndex * 64;
    const blockLen = Math.min(64, chunkBytes.length - offset);
    let flags = 0;
    if (blockIndex === 0) flags |= CHUNK_START;
    if (blockIndex === blocks - 1) flags |= CHUNK_END;
    const words = loadBlock(chunkBytes, offset, Math.max(0, blockLen));
    if (blockIndex < blocks - 1) {
      const out = compress(cv, words, chunkCounter, blockLen, flags);
      cv = out.subarray(0, 8);
    } else {
      return { inputCv: cv, blockWords: words, blockLen, flags };
    }
  }
  throw new Error("unreachable: chunk has no final block");
}

function outputChainingValue(out, counter) {
  const compressed = compress(
    out.inputCv,
    out.blockWords,
    counter,
    out.blockLen,
    out.flags,
  );
  return compressed.subarray(0, 8);
}

function parentOutput(leftCv, rightCv) {
  const words = new Uint32Array(16);
  words.set(leftCv, 0);
  words.set(rightCv, 8);
  return { inputCv: IV, blockWords: words, blockLen: 64, flags: PARENT };
}

function largestPowerOfTwoLessThan(n) {
  let k = 1;
  while (k * 2 < n) k *= 2;
  return k;
}

// Recursively hashes chunks [start, end) and returns either an Output (for nodes that
// might become the root) or a chaining value. `finalize` selects the root output.
function hashSubtree(chunks, start, end, finalize) {
  const count = end - start;
  if (count === 1) {
    const out = chunkOutput(chunks[start], start);
    if (finalize) return finalizeOutput(out, start);
    return outputChainingValue(out, start);
  }
  const split = largestPowerOfTwoLessThan(count);
  const left = hashSubtree(chunks, start, start + split, false);
  const right = hashSubtree(chunks, start + split, end, false);
  const parent = parentOutput(left, right);
  if (finalize) return finalizeOutput(parent, 0);
  return outputChainingValue(parent, 0);
}

function finalizeOutput(out, counter) {
  const compressed = compress(out.inputCv, out.blockWords, counter, out.blockLen, out.flags | ROOT);
  const bytes = new Uint8Array(32);
  const view = new DataView(bytes.buffer);
  for (let i = 0; i < 8; i++) view.setUint32(i * 4, compressed[i], true);
  return bytes;
}

/**
 * Computes the 32-byte BLAKE3 digest of `input` (string UTF-8 or Uint8Array).
 * @param {string | Uint8Array} input
 * @returns {Uint8Array}
 */
export function blake3(input) {
  const bytes =
    typeof input === "string" ? new TextEncoder().encode(input) : input;
  if (!(bytes instanceof Uint8Array)) {
    throw new TypeError("blake3 expects a string or Uint8Array");
  }
  const chunks = [];
  if (bytes.length === 0) {
    chunks.push(bytes);
  } else {
    for (let offset = 0; offset < bytes.length; offset += 1024) {
      chunks.push(bytes.subarray(offset, Math.min(offset + 1024, bytes.length)));
    }
  }
  return hashSubtree(chunks, 0, chunks.length, true);
}

/**
 * Computes the lowercase hexadecimal BLAKE3 digest of `input`.
 * @param {string | Uint8Array} input
 * @returns {string}
 */
export function blake3Hex(input) {
  const digest = blake3(input);
  let hex = "";
  for (let i = 0; i < digest.length; i++) {
    hex += digest[i].toString(16).padStart(2, "0");
  }
  return hex;
}

export default blake3;
