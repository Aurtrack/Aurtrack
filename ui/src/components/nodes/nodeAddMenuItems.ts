// 浮动「添加节点」菜单条目构建与搜索过滤纯函数（重复区 + 原语目录分类 + 工程内节点组）。

import type { GroupSummaryDto, NodeTypeInfoDto } from '../../lib/bindings';
import type { I18nKey } from '../../lib/i18n';
import { CATEGORY_HEADER_STYLE } from '../../lib/nodes/compatibility';
import { NODE_CATEGORIES, type NodeCategory, type NodePosition } from '../../lib/nodes/types';
import { HIDDEN_CATALOG_TYPES, categoryLabelKey, toCategory } from './nodeUiHelpers';

export interface AddMenuItem {
  key: string;
  section: string;
  sectionAccent: string;
  title: string;
  subtitle: string;
  kind: 'repeat_zone' | 'primitive' | 'group_ref';
  typeId?: string;
  groupRef?: string;
  worldPos: NodePosition;
}

/** 根据搜索关键字组装过滤后的「添加节点」平铺条目（保留分类顺序供键盘上下键导航）。 */
export function buildAddMenuItems(params: {
  query: string;
  worldPos: NodePosition;
  catalog: readonly NodeTypeInfoDto[];
  projectGroups: readonly GroupSummaryDto[];
  currentGroupId: string | null;
  t: (key: I18nKey) => string;
}): AddMenuItem[] {
  const { worldPos, catalog, projectGroups, currentGroupId, t } = params;
  const q = params.query.trim().toLowerCase();
  const matches = (parts: string[]): boolean =>
    q.length === 0 || parts.some((p) => p.toLowerCase().includes(q));

  const result: AddMenuItem[] = [];

  // 1. 特殊成对条目：重复区
  const repeatLabel = '重复区 (Repeat Zone)';
  const repeatSub = t('nodes.addMenu.repeatZoneItem');
  if (matches([repeatLabel, repeatSub, 'zone.repeat.input', 'zone.repeat.output', 'repeat', 'zone'])) {
    result.push({
      key: '__repeat_zone__',
      section: t('nodes.cat.zone'),
      sectionAccent: '#7c3aed',
      title: repeatLabel,
      subtitle: repeatSub,
      kind: 'repeat_zone',
      worldPos,
    });
  }

  // 2. 静态原语目录（过滤内部边界/成对节点并按标准分类排序）
  const byCat = new Map<NodeCategory, NodeTypeInfoDto[]>();
  for (const info of catalog) {
    if (HIDDEN_CATALOG_TYPES.has(info.id)) continue;
    const cat = toCategory(info.category);
    const catText = t(categoryLabelKey(cat));
    if (!matches([info.name, info.id, info.category, catText])) continue;
    const bucket = byCat.get(cat) ?? [];
    bucket.push(info);
    byCat.set(cat, bucket);
  }

  for (const cat of NODE_CATEGORIES) {
    const bucket = byCat.get(cat);
    if (!bucket || bucket.length === 0) continue;
    const section = t(categoryLabelKey(cat));
    const accent = CATEGORY_HEADER_STYLE[cat].accent;
    for (const info of bucket) {
      result.push({
        key: `cat:${info.id}`,
        section,
        sectionAccent: accent,
        title: info.name,
        subtitle: info.id,
        kind: 'primitive',
        typeId: info.id,
        worldPos,
      });
    }
  }

  // 3. 工程内可复用节点组（排除当前组以防直接自递归）
  const groupSection = '工程内节点组';
  const groupSectionAlt = t('nodes.addMenu.groupSection');
  for (const g of projectGroups) {
    if (g.id === currentGroupId) continue;
    if (!matches([g.name, g.id, g.description, groupSection, groupSectionAlt])) continue;
    result.push({
      key: `grp:${g.id}`,
      section: groupSection,
      sectionAccent: CATEGORY_HEADER_STYLE.group.accent,
      title: g.name,
      subtitle: `${g.node_count}N · ${g.id}`,
      kind: 'group_ref',
      groupRef: g.id,
      worldPos,
    });
  }

  return result;
}
