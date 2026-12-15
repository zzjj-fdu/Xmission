type Point = { x: number; y: number };
type Size = { width: number; height: number };
type Area = { position: Point; size: Size };
export type WidgetEdge = 'left' | 'right';

export function nearEdge(p: Point, size: Size, area: Area, scale: number): WidgetEdge | null {
  const left = p.x - area.position.x;
  const right = area.position.x + area.size.width - (p.x + size.width);
  if (left + size.width <= 0 || right + size.width <= 0) return null;
  if (Math.min(left, right) > 28 * scale) return null;
  return left <= right ? 'left' : 'right';
}

export function edgePosition(side: WidgetEdge, area: Area, size: Size, y: number): Point {
  return {
    x: side === 'left' ? area.position.x : area.position.x + Math.max(0, area.size.width - size.width),
    y: Math.max(area.position.y, Math.min(y, area.position.y + area.size.height - size.height)),
  };
}
