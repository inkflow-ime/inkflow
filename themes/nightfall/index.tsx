import {art, chip, collection, candidateStrip, pagerWidth, draw, pager, rounded} from "../../sdk/sdk"
import type {DrawOp} from "../../sdk/sdk"

export default collection(s => {
  const accents: DrawOp[] = []
  let x = 6
  const words = s.items.map(c => {
    const left = x, w = Math.ceil(c.width)+26
    x += w
    if (c.selected) {
      accents.push(draw.roundedRect([left,5,w,32],7,"#343B43"),
        draw.roundedRect([left+9,12,c.numberWidth+7,18],5,"#99F6D7"))
    }
    return chip(c,left,5,w,32,rounded(w,32,7),"#00000000",
      c.selected ? "#FFFFFF" : "#DADEE7", c.selected ? "#102B27" : "#919CAF")
  })
  const width = x+6
  if (s.height<44 || width+pagerWidth(s)>s.maxWidth || s.items.some(c=>c.tileHeight>30)) {
    return candidateStrip(s, {
      background:"#191D24", selected:"#343B43", hover:"#444953",
      text:"#DADEE7", active:"#FFFFFF", secondary:"#99F6D7", radius:7
    })
  }
  return <box w={width} h={s.height}>
    {pager(s,width)}
    {art(width,s.height,[
      draw.roundedRect([2,3,width-4,40],11,"#090D1830"),
      draw.roundedRect([1,1,width-2,40],11,"#444953"),
      draw.roundedRect([2,2,width-4,38],10,"#191D24"),...accents
    ])}
    {words}
  </box>
})
