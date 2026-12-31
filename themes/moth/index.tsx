import {art, chip, collection, candidateStrip, pagerWidth, draw, pager, path, rounded, sticker} from "../../sdk/sdk"
import type {DrawOp} from "../../sdk/sdk"

function petal(x:number, y:number, w:number, h:number) {
  return [path.moveTo([x,y+h/2]),
    path.cubicTo([x+w*.28,y-h/6],[x+w*.72,y-h/6],[x+w,y+h/2]),
    path.cubicTo([x+w*.72,y+h*7/6],[x+w*.28,y+h*7/6],[x,y+h/2]), path.close()]
}

export default collection(s => {
  const widths = s.items.map(c => Math.ceil(c.width)+24)
  const span = widths.reduce((a,b) => a+b, 0)
  const w = Math.max(298, span+149)
  if (s.height<108 || w+pagerWidth(s)>s.maxWidth || s.items.some(c=>c.tileHeight>32)) {
    return candidateStrip(s, {
      background:"#442339", selected:"#FFDE97", hover:"#AA6472",
      text:"#FFF4E6", active:"#2C0820", secondary:"#C68767", radius:16
    })
  }
  let x = 103+Math.floor((w-span-149)/2)
  const gold: DrawOp[] = []
  const items = s.items.map((c,i) => {
    const width = widths[i], left = x
    x += width
    if (c.selected) {
      gold.push(draw.fillPath(petal(left,31,width,38),"#FFE6AF"),
        draw.fillPath(petal(left+2,32,width-4,36),"#C98443"),
        draw.fillPath(petal(left+4,33,width-8,34),"#FFDE97"),
        draw.fillPath(petal(left+8,34,width-16,28),"#FFEFC9"))
    }
    return chip(c, left, 31, width, 38, c.selected ? petal(0,0,width,38) : rounded(width,38,5),
      "#00000000", c.selected ? "#2C0820" : "#FFF4E6", c.selected ? "#873F32" : "#F2B895")
  })
  return <box w={w} h={s.height}>
    {pager(s,w)}
    <box key="backdrop" pin={{left:0,top:0}} w={w} h={s.height}>
      {sticker("wings.png",0,0,130,108)}
      {sticker("vine.png",130,0,w-193,108)}
      {sticker("moon.png",w-63,0,63,108)}
    </box>
    {art(w,s.height,gold)}
    {items}
  </box>
})
