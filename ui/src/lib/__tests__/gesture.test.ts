import { describe, expect, it, vi } from 'vitest';
import { GestureSession, nextGestureId } from '../gesture';

describe('GestureSession', () => {
  it('拖拽期间高频触发实时预览，松手时仅提交单条携带唯一 gestureId 的命令', async () => {
    const onPreview = vi.fn();
    const onCommit = vi.fn();
    const session = new GestureSession<number>(1.0, { onPreview, onCommit }, 'fader');

    expect(session.isActive).toBe(true);
    expect(session.gestureId.startsWith('fader-')).toBe(true);

    session.update(0.8);
    session.update(0.6);
    session.update(0.45);

    expect(onPreview).toHaveBeenCalledTimes(3);
    expect(onCommit).not.toHaveBeenCalled();

    const committed = await session.commit();
    expect(committed).toBe(true);
    expect(session.isActive).toBe(false);
    expect(onCommit).toHaveBeenCalledTimes(1);
    expect(onCommit).toHaveBeenCalledWith(0.45, session.gestureId);

    // 结束后再次 update/commit 不再产生副作用。
    session.update(0.2);
    expect(await session.commit()).toBe(false);
    expect(onCommit).toHaveBeenCalledTimes(1);
  });

  it('未修改数值直接松手时跳过命令提交，避免写入冗余撤销记录', async () => {
    const onPreview = vi.fn();
    const onCommit = vi.fn();
    const session = new GestureSession(0.5, { onPreview, onCommit });

    const committed = await session.commit();
    expect(committed).toBe(false);
    expect(onCommit).not.toHaveBeenCalled();
  });

  it('取消手势时恢复初始预览值且不触发命令提交', async () => {
    const onPreview = vi.fn();
    const onCommit = vi.fn();
    const session = new GestureSession<number>(1.0, { onPreview, onCommit });

    session.update(0.25);
    await session.cancel();

    expect(session.isActive).toBe(false);
    expect(onCommit).not.toHaveBeenCalled();
    expect(onPreview).toHaveBeenLastCalledWith(1.0);
    expect(nextGestureId('x')).not.toBe(nextGestureId('x'));
  });
});
