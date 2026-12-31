import {draw, path} from "../../../sdk/graphics"
const curve = [
  path.moveTo([5,5]),
  path.lineTo([20,7]),
  path.quadTo([15,35], [35,20]),
  path.cubicTo([40,40], [25,50], [58,28]),
  path.polygon([[2,2],[80,2],[35,60]]),
  path.close()
]
const all = [
  draw.stroke([[1,1],[20,20]], 2, "#55AABB"),
  draw.strokeWith([[1,1],[20,20]], false, 2, "round", "#55AABB"),
  draw.line([0,0], [15,15], 2, "round", "#55AABB"),
  draw.segment([0,0], [15,15], 2, "round", "#55AABB"),
  draw.fill([[2,2],[80,2],[35,60]], "#55AABB"),
  draw.fillCrisp([[2,2],[80,2],[35,60]], "#55AABB"),
  draw.rect([1,2,70,30], "#55AABB"),
  draw.roundedRect([1,2,70,30], 5, "#55AABB"),
  draw.roundedRectCorners([1,2,70,30], [1,2,3,4], "#55AABB"),
  draw.strokePath(curve, 2, "round", "#55AABB"),
  draw.fillPath(curve, "#55AABB"),
  draw.fillPathWith(curve, "evenOdd", "#55AABB"),
  draw.fillPathCrisp(curve, "#55AABB"),
  draw.fillPathCrispWith(curve, "evenOdd", "#55AABB")
]
export default {render() {return <box><imeCanvas key="all" w={180} h={120} ops={all} /></box>}}
