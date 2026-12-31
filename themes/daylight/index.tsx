import {arc, art, chip, collection, candidateStrip, draw, ime, rounded} from "../../sdk/sdk"
import type {DrawOp} from "../../sdk/sdk"

const red = "#D83619"
export default collection(s => {
  const marks: DrawOp[] = []
  let x = 33
  const words = s.items.map(c => {
    const left = x, w = Math.ceil(c.width)+24
    x += w
    if (c.selected) marks.push(draw.rect([left+12,37,w-24,2],red))
    return chip(c,left,3,w,38,rounded(w,38,2),"#00000000",
      c.selected ? "#111112" : "#343539", c.selected ? red : "#74777C")
  })
  const paged = s.hasPrev || s.hasNext
  const width = x+(paged ? 54 : 5)
  if (s.height<46 || width>s.maxWidth || s.items.some(c=>c.tileHeight>36)) {
    return candidateStrip(s, {
      background:"#FFFFFF", selected:"#FFE9E7", hover:"#FFF2F1",
      text:"#111111", active:"#D83619", secondary:"#666666", radius:5
    })
  }
  return <box w={width} h={s.height}>
    <imeFrame frameWidth={width}/>
    {art(width,s.height,[
      draw.roundedRect([2,3,width-4,42],5,"#00000020"),
      draw.roundedRect([1,1,width-2,42],5,"#C8C9C8"),
      draw.roundedRect([2,2,width-4,40],4,"#FFFFFF"),
      draw.fill(arc(20,26,8,Math.PI,Math.PI*2,18),red),
      draw.rect([9,26,22,1.5],"#171717"), ...marks
    ])}
    {words}
    {paged && <imeRegion key="page" pin={{left:x,top:4}} w={50} h={36}>
      <row w={50} h={36}>
        <box center w={25} h={36} disabled={!s.hasPrev} onPress={()=>ime.page("prev")}>
          <text size={19} color={s.hasPrev ? "#191919" : "#C6C7CB"}>‹</text>
        </box>
        <box center w={25} h={36} disabled={!s.hasNext} onPress={()=>ime.page("next")}>
          <text size={19} color={s.hasNext ? "#191919" : "#C6C7CB"}>›</text>
        </box>
      </row>
    </imeRegion>}
  </box>
})
