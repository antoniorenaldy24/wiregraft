/// <reference types="node" />
import "@testing-library/jest-dom/vitest";

import { webcrypto } from "node:crypto";

import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// jsdom does not provide SubtleCrypto; Node's WebCrypto is the same API the browser has.
if (!(globalThis.crypto as Crypto | undefined)?.subtle) {
  Object.defineProperty(globalThis, "crypto", { value: webcrypto, configurable: true });
}

afterEach(() => {
  cleanup();
});
