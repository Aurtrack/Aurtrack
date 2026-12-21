// M6 混音拓扑防环计算、批量分轨导出命令封装与命令面板多词模糊匹配工具。

import type { RenderStemsArgs, RenderStemsResultDto } from '../api';
import type { BusDto } from '../bindings';
import { daw } from './daw.svelte';

/**
 * 计算源总线可安全路由（`output_bus` 或 `send`）的目标总线集合：
 * 通过沿 `output_bus_id` 与 `sends` 建图后的反向 BFS，排除源总线自身及其全部上游祖先，
 * 确保任意选择均严格构成有向无环图（DAG）。
 */
export function reachableBusTargets(sourceBusId: string, buses: readonly BusDto[]): BusDto[] {
  const incoming = new Map<string, string[]>();
  const addIncoming = (targetId: string, fromId: string) => {
    const list = incoming.get(targetId);
    if (list) list.push(fromId);
    else incoming.set(targetId, [fromId]);
  };

  for (const bus of buses) {
    if (bus.output_bus_id) {
      addIncoming(bus.output_bus_id, bus.id);
    }
    for (const send of bus.sends) {
      addIncoming(send.target_bus_id, bus.id);
    }
  }

  const blocked = new Set<string>([sourceBusId]);
  const queue: string[] = [sourceBusId];
  while (queue.length > 0) {
    const current = queue.shift();
    if (!current) continue;
    const upstreamList = incoming.get(current);
    if (!upstreamList) continue;
    for (const upstreamId of upstreamList) {
      if (!blocked.has(upstreamId)) {
        blocked.add(upstreamId);
        queue.push(upstreamId);
      }
    }
  }

  return buses.filter((bus) => !blocked.has(bus.id));
}

/**
 * 调用统一命令 `render.stems` 批量导出分轨 WAV，
 * 成功后缓存分轨报告到 `daw.stemsReport` 并弹出本地化成功提示。
 */
export async function renderStems(args: RenderStemsArgs): Promise<RenderStemsResultDto | null> {
  const payload: Record<string, unknown> = { ...args };
  const data = await daw.runCommand<RenderStemsResultDto>('render.stems', payload, {
    skipRefresh: true,
  });
  if (data) {
    daw.stemsReport = data;
    daw.showToast(daw.t('toast.stemsExported', { count: data.stems.length }), 'success');
  }
  return data;
}

/**
 * 面向命令面板与扩展检索的轻量级多词模糊匹配：
 * 按空白分词并忽略大小写，所有检索词均须出现在目标文本中。
 */
export function fuzzyMatch(query: string, text: string): boolean {
  const trimmed = query.trim().toLowerCase();
  if (trimmed.length === 0) return true;
  const haystack = text.toLowerCase();
  return trimmed.split(/\s+/).every((token) => haystack.includes(token));
}
