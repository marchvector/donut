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
