/** 查询结果页。后台预取不能盖过用户刚点的那一页，也不能在重新执行后还交回旧数据。 */
export class PageBook<T> {
  private readonly cache = new Map<string, T>()
  private readonly inflight = new Map<string, Promise<T>>()
  private epoch = 0
  private backgroundKey: string | null = null

  constructor(private readonly capacity: number) {}

  peek(key: string): T | undefined {
    return this.cache.get(key)
  }

  /** 丢掉这一批已完成的页。进行中的同名请求也不再交给下一次。 */
  invalidate(prefix: string): void {
    this.forget(prefix)
    this.epoch += 1
  }

  /** 用户取消后，进行中的那一页不再写入缓存，也不再被下一次接上。 */
  discardPending(): void {
    this.backgroundKey = null
    this.inflight.clear()
    this.epoch += 1
  }

  /**
   * 用户要的就是正在预取的那一页时，返回 false，调用方直接等它。
   * 要的是别的东西时，作废预取并返回 true，调用方去取消数据库里那条查询。
   */
  preemptUnless(key: string): boolean {
    if (!this.backgroundKey || this.backgroundKey === key) return false
    this.inflight.delete(this.backgroundKey)
    this.backgroundKey = null
    this.epoch += 1
    return true
  }

  private forget(prefix: string): void {
    for (const key of [...this.cache.keys()]) {
      if (key.startsWith(prefix)) this.cache.delete(key)
    }
    for (const key of [...this.inflight.keys()]) {
      if (key.startsWith(prefix)) this.inflight.delete(key)
    }
  }

  share(key: string, load: () => Promise<T>, fresh = false): Promise<T> {
    if (fresh) {
      this.cache.delete(key)
      this.epoch += 1
    }
    const token = this.epoch
    if (!fresh) {
      if (this.cache.has(key)) return Promise.resolve(this.cache.get(key) as T)
      const pending = this.inflight.get(key)
      if (pending) return pending
    }
    const task = load()
      .then((result) => {
        if (token === this.epoch) this.remember(key, result)
        return result
      })
      .finally(() => {
        if (this.inflight.get(key) === task) this.inflight.delete(key)
      })
    this.inflight.set(key, task)
    return task
  }

  prefetch(key: string, load: () => Promise<T>): void {
    if (this.cache.has(key) || this.inflight.has(key)) return
    this.backgroundKey = key
    void this.share(key, load)
      .catch(() => undefined)
      .finally(() => {
        if (this.backgroundKey === key) this.backgroundKey = null
      })
  }

  private remember(key: string, result: T): void {
    this.cache.delete(key)
    this.cache.set(key, result)
    while (this.cache.size > this.capacity) {
      const oldest = this.cache.keys().next().value
      if (oldest === undefined) break
      this.cache.delete(oldest)
    }
  }
}
