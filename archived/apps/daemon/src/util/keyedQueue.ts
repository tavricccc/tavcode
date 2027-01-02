/** Serialize short mutations per key. Long-running work stays outside the queue. */
export class KeyedQueue {
  private readonly tails = new Map<string, Promise<void>>();

  async run<T>(key: string, action: () => Promise<T>): Promise<T> {
    const previous = this.tails.get(key);
    let release!: () => void;
    const done = new Promise<void>(resolve => { release = resolve; });
    this.tails.set(key, done);
    if (previous) await previous;
    try {
      return await action();
    } finally {
      release();
      if (this.tails.get(key) === done) this.tails.delete(key);
    }
  }
}
