// What the relay keeps: each notifier's public key, and (notifier id, route id) -> device token.
// Nothing else: no push contents, no counts, no IP addresses, no timestamps.

export interface Device {
  platform: "ios" | "android";
  /** iOS: "sandbox" or "production" (which APNs host). Android: "debug" or "release". */
  env: string;
  token: string;
}

export interface NotifierRecord {
  /** Raw Ed25519 public key, base64url. */
  pk: string;
}

export interface Store {
  getNotifier(nid: string): Promise<NotifierRecord | null>;
  putNotifier(nid: string, rec: NotifierRecord): Promise<void>;
  getRoute(nid: string, route: string): Promise<Device | null>;
  putRoute(nid: string, route: string, device: Device): Promise<void>;
  deleteRoute(nid: string, route: string): Promise<void>;
  /** The notifier and every route it registered. */
  deleteNotifier(nid: string): Promise<void>;
}

/** Cloudflare KV. Keys: `n:<nid>` and `r:<nid>:<route>`. KV is eventually consistent (up to
 * about a minute across locations), which is fine for registrations that change rarely. */
export class KvStore implements Store {
  constructor(private kv: KVNamespace) {}

  async getNotifier(nid: string) {
    return this.kv.get<NotifierRecord>(`n:${nid}`, "json");
  }
  async putNotifier(nid: string, rec: NotifierRecord) {
    await this.kv.put(`n:${nid}`, JSON.stringify(rec));
  }
  async getRoute(nid: string, route: string) {
    return this.kv.get<Device>(`r:${nid}:${route}`, "json");
  }
  async putRoute(nid: string, route: string, device: Device) {
    await this.kv.put(`r:${nid}:${route}`, JSON.stringify(device));
  }
  async deleteRoute(nid: string, route: string) {
    await this.kv.delete(`r:${nid}:${route}`);
  }
  async deleteNotifier(nid: string) {
    let cursor: string | undefined;
    do {
      const page = await this.kv.list({ prefix: `r:${nid}:`, cursor });
      await Promise.all(page.keys.map((k) => this.kv.delete(k.name)));
      cursor = page.list_complete ? undefined : page.cursor;
    } while (cursor);
    await this.kv.delete(`n:${nid}`);
  }
}

/** In memory, for tests and local tooling. */
export class MemoryStore implements Store {
  notifiers = new Map<string, NotifierRecord>();
  routes = new Map<string, Device>();

  async getNotifier(nid: string) {
    return this.notifiers.get(nid) ?? null;
  }
  async putNotifier(nid: string, rec: NotifierRecord) {
    this.notifiers.set(nid, rec);
  }
  async getRoute(nid: string, route: string) {
    return this.routes.get(`${nid}:${route}`) ?? null;
  }
  async putRoute(nid: string, route: string, device: Device) {
    this.routes.set(`${nid}:${route}`, device);
  }
  async deleteRoute(nid: string, route: string) {
    this.routes.delete(`${nid}:${route}`);
  }
  async deleteNotifier(nid: string) {
    for (const k of [...this.routes.keys()]) if (k.startsWith(`${nid}:`)) this.routes.delete(k);
    this.notifiers.delete(nid);
  }
}
