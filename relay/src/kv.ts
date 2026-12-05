// The Worker's store: Cloudflare KV (store.ts has the interface; node/file-store.ts is the Node
// server's).

import type { Device, NotifierRecord, Store } from "./store";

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
