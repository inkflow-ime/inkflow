import {art, chip, collection, candidateStrip, pagerWidth, draw, pager, rounded} from "../../sdk/sdk"
import type {DrawOp, Ink} from "../../sdk/sdk"

export default collection(s => {
  const ops: DrawOp[] = []
  let x = 4
  const keys = s.items.map(c => {
    const left = x, w = Math.ceil(c.width) + 31
    x += w + 6
    // Keep the footprint fixed while the face sinks toward the base.
    const active = c.selected, y = active ? 8 : 3
    const box = (dx:number, top:number, width:number, height:number, r:number, ink:Ink) =>
      ops.push(draw.roundedRect([left+dx, top, width, height], r, ink))
    box(-2, 6, w+4, 56, 13, "#18233418")
    box(0, 7, w, 53, 11, "#17203435")
    box(0, 8, w, 50, 11, active ? "#8B2C0F" : "#79756D")
    box(0, 6, w, 50, 11, active ? "#C5410C" : "#B2ACA0")
    box(0, y, w, 46, 11, active ? "#FF8243" : "#FFFCF4")
    box(1, y+2, w-2, 44, 10, active ? "#F15910" : "#E8E3D9")
    box(2, y+3, w-4, 40, 9, active ? "#FF691D" : "#F3EFE7")
    for (let j=-1; j<=1; j++) {
      const dx = Math.floor(w/2)+j*4
      box(dx, y+37, 2, 5, 1, "#38270A50")
      box(dx, y+37, 1, 4, 0.5, "#FFFFFFBC")
    }
    if (active) {
      box(w-13, y+3, 10, 10, 5, "#FFD65062")
      box(w-10, y+6, 4, 4, 2, "#FFFFD6")
    }
    return chip(c, left, 3, w, 55, rounded(w,55,11), "#00000000",
      "#171511", "#29221C", w/2, y+18)
  })
  const width = x-2
  if (s.height<64 || width+pagerWidth(s)>s.maxWidth || s.items.some(c=>c.tileHeight>36)) {
    return candidateStrip(s, {
      background:"#FFF8EB", selected:"#FF7424", hover:"#FFE2BF",
      text:"#29221C", active:"#171511", secondary:"#574532", radius:11
    })
  }
  return <box w={width} h={s.height}>
    {pager(s,width)}
    {art(width,s.height,ops)}
    {keys}
  </box>
})
