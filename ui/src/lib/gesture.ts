// 连续交互手势会话：拖拽期间只发送轻量实时预览，松手时用唯一 gesture_id 提交单条可撤销命令。

let gestureCounter = 0;

/** 生成全局唯一的手势标识，与后端 UndoPolicy::CoalesceByGesture 契约对接。 */
export function nextGestureId(prefix = 'gesture'): string {
  gestureCounter += 1;
  return `${prefix}-${Date.now().toString(36)}-${gestureCounter}`;
}

export interface GestureCallbacks<T> {
  /** 拖拽过程中实时下发预览（走无锁音频控制通道，不污染撤销栈）。 */
  onPreview: (value: T) => void | Promise<void>;
  /** 松手确认时提交单条持久化文档命令（携带本次手势唯一 `gestureId`）。 */
  onCommit: (value: T, gestureId: string) => void | Promise<void>;
  /** 取消手势时可选恢复到起始值。 */
  onCancel?: (initialValue: T) => void | Promise<void>;
}

/**
 * 封装推子、旋钮、声像、片段拖拽等连续交互的生命周期：
 * - `update(val)` 高频触发实时预览，不产生撤销历史；
 * - `commit()` 仅在数值确实改变过时提交 1 次文档命令，保证一次拖拽对应一次撤销；
 * - `cancel()` 放弃提交并将实时预览还原到初始值。
 */
export class GestureSession<T> {
  readonly gestureId: string;
  private readonly initialValue: T;
  private currentValue: T;
  private dirty = false;
  private finished = false;
  private readonly callbacks: GestureCallbacks<T>;

  constructor(initialValue: T, callbacks: GestureCallbacks<T>, prefix = 'gesture') {
    this.gestureId = nextGestureId(prefix);
    this.initialValue = initialValue;
    this.currentValue = initialValue;
    this.callbacks = callbacks;
  }

  get isActive(): boolean {
    return !this.finished;
  }

  get latestValue(): T {
    return this.currentValue;
  }

  /** 推送最新交互值并触发实时预览。 */
  update(nextValue: T): void {
    if (this.finished) return;
    this.currentValue = nextValue;
    this.dirty = true;
    void this.callbacks.onPreview(nextValue);
  }

  /** 结束手势并将最终值作为单条撤销记录提交；若从未变动则跳过命令提交。 */
  async commit(finalValue?: T): Promise<boolean> {
    if (this.finished) return false;
    if (finalValue !== undefined) {
      this.currentValue = finalValue;
      this.dirty = true;
    }
    this.finished = true;
    if (!this.dirty) {
      return false;
    }
    await this.callbacks.onCommit(this.currentValue, this.gestureId);
    return true;
  }

  /** 取消手势，恢复初始预览值且不触发命令提交。 */
  async cancel(): Promise<void> {
    if (this.finished) return;
    this.finished = true;
    this.currentValue = this.initialValue;
    if (this.callbacks.onCancel) {
      await this.callbacks.onCancel(this.initialValue);
    } else if (this.dirty) {
      await this.callbacks.onPreview(this.initialValue);
    }
  }
}
