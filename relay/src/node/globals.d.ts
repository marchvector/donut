// Node's types have WebCrypto's key type under `webcrypto`; the shared code names it as the
// Workers runtime (and browsers) do.
declare global {
  type CryptoKey = import("node:crypto").webcrypto.CryptoKey;
}
export {};
