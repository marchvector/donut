// The Node server's store: the same records as the Worker's KV (notifier public keys and
// (notifier, route) -> device token, nothing else), in one JSON file. Every change rewrites the
// file atomically (a 0600 temp file, fsync, rename), one write at a time, so a crash leaves the
// old file or the new one, never half of either. Fine for the relay's size (one small record per
// phone); a much larger deployment would want SQLite behind the same `Store` interface.

import { promises as fs } from "node:fs";
import * as path from "node:path";
import type { Device, NotifierRecord, Store } from "../store";

interface Data {
  version: 1;
  notifiers: Record<string, NotifierRecord>;
  routes: Record<string, Record<string, Device>>;
}

export class FileStore implements Store {
  private data: Data = { version: 1, notifiers: {}, routes: {} };
  private queue: Promise<void> = Promise.resolve();

  private constructor(private file: string) {}

  /** Opens (or starts) the store at `file`; its folder must exist. */
  static async open(file: string): Promise<FileStore> {
    const s = new FileStore(file);
    try {
      const v = JSON.parse(await fs.readFile(file, "utf8")) as Partial<Data>;
      if (v.version !== 1 || typeof v.notifiers !== "object" || typeof v.routes !== "object") throw new Error(`${file}: not a relay store`);
      s.data = { version: 1, notifiers: v.notifiers ?? {}, routes: v.routes ?? {} };
    } catch (e) {
      if ((e as NodeJS.ErrnoException).code !== "ENOENT") throw e;
    }
    return s;
  }

  private save(): Promise<void> {
    const text = JSON.stringify(this.data);
    const run = async () => {
      const tmp = path.join(path.dirname(this.file), `.${path.basename(this.file)}.${process.pid}.tmp`);
      const fh = await fs.open(tmp, "w", 0o600);
      try {
        await fh.writeFile(text);
        await fh.sync();
      } finally {
        await fh.close();
      }
      await fs.rename(tmp, this.file);
    };
    // One write at a time, in order; a failed write doesn't block the next one.
    const next = this.queue.then(run, run);
    this.queue = next.catch(() => {});
    return next;
  }

  async getNotifier(nid: string) {
    return this.data.notifiers[nid] ?? null;
  }
  async putNotifier(nid: string, rec: NotifierRecord) {
    this.data.notifiers[nid] = { pk: rec.pk };
    await this.save();
  }
  async getRoute(nid: string, route: string) {
    return this.data.routes[nid]?.[route] ?? null;
  }
  async putRoute(nid: string, route: string, device: Device) {
    (this.data.routes[nid] ??= {})[route] = { platform: device.platform, env: device.env, token: device.token };
    await this.save();
  }
  async deleteRoute(nid: string, route: string) {
    if (!this.data.routes[nid]?.[route]) return;
    delete this.data.routes[nid][route];
    if (Object.keys(this.data.routes[nid]).length === 0) delete this.data.routes[nid];
    await this.save();
  }
  async deleteNotifier(nid: string) {
    delete this.data.routes[nid];
    delete this.data.notifiers[nid];
    await this.save();
  }
}
