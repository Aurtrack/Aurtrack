<script lang="ts">
  // 重复区（Repeat Zone）SVG 蓝图虚线包围框与顶部迭代次数徽章。

  import type { RepeatZoneFrameBox } from '../../lib/nodes/geometry';

  interface Props {
    frame: RepeatZoneFrameBox;
  }

  let { frame }: Props = $props();

  const badgeText = $derived(`REPEAT ×${frame.iterations}`);
  const badgeWidth = $derived(Math.max(76, badgeText.length * 6.8 + 14));
</script>

<g class="repeat-zone-frame" data-zone-id={frame.zoneId}>
  <rect
    x={frame.rect.x}
    y={frame.rect.y}
    width={frame.rect.width}
    height={frame.rect.height}
    rx="6"
    ry="6"
    fill="rgba(109, 40, 217, 0.055)"
    stroke="#7c3aed"
    stroke-width="1.5"
    stroke-dasharray="6 4"
  />

  <rect
    x={frame.rect.x + 10}
    y={frame.rect.y + 8}
    width={badgeWidth}
    height="18"
    rx="3"
    ry="3"
    fill="#ede9fe"
    stroke="#7c3aed"
    stroke-width="1"
  />

  <text
    x={frame.rect.x + 10 + badgeWidth / 2}
    y={frame.rect.y + 20.5}
    text-anchor="middle"
    class="zone-pill-text"
  >
    {badgeText}
  </text>

  <text
    x={frame.rect.x + 16 + badgeWidth}
    y={frame.rect.y + 20.5}
    class="zone-id-text"
  >
    {frame.zoneId}
  </text>
</g>

<style>
  .repeat-zone-frame {
    pointer-events: none;
  }

  .zone-pill-text {
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 700;
    fill: #5b21b6;
    letter-spacing: 0.04em;
    user-select: none;
  }

  .zone-id-text {
    font-family: var(--font-mono);
    font-size: 9px;
    fill: #6d28d9;
    opacity: 0.72;
    user-select: none;
  }
</style>
