import {art, chip, draw, ime, labels, preeditLine, withPreedit, rounded, sticker, theme} from "../../sdk/sdk"
import type {DrawOp, Ink} from "../../sdk/sdk"

const blue = "#082D87", paper = "#FFF5DC", yellow = "#FFDA10"

export default theme(s => {
  const top = preeditLine(s)
  const step = s.items.reduce((n,c)=>Math.max(n,c.tileHeight+4),34)
  const required = s.items.reduce((n,c) => Math.max(n, Math.ceil(c.width)+78), 144)
  const w = Math.min(s.maxWidth,required)
  const rows = Math.min(9,s.items.length,Math.max(1,Math.floor((s.height-top-68)/step))), stub = 8 + rows*step
  const h = stub + 60, stop = w-19
  const ops: DrawOp[] = []
  function dot(x:number,y:number,r:number,color:Ink) {
    ops.push(draw.roundedRect([x-r,y-r,r*2,r*2], r, color))
  }
  const ticket = (d:number, color:Ink) => ops.push(draw.fill([
    [10,2+d],[w-10,2+d],[w-2-d,10],[w-2-d,stub-4],[w-7-d,stub],
    [w-2-d,stub+4],[w-2-d,h-10],[w-10,h-2-d],[10,h-2-d],[2+d,h-10],
    [2+d,stub+4],[7+d,stub],[2+d,stub-4],[2+d,10]
  ],color))
  ticket(0,blue)
  ticket(2,paper)
  for (let x=12; x<w-9; x+=6) dot(x, stub, 1.1, "#AC9978")
  const scroll = s.items.length>rows || required>w
  const tiles = scroll ? [] : s.items.map((c,i) => {
    const y = 5+i*step, mid = y+step/2, ink = c.selected ? yellow : blue
    if (c.selected) ops.push(draw.rect([4,y,w-8,step],blue))
    if (i) ops.push(draw.rect([4,y,w-8,1],blue))
    ops.push(draw.rect([19+c.numberWidth,y+5,1,step-10],c.selected ? "#D7DEFD" : "#8294BD"))
    const top = i ? y : mid, bottom = i===rows-1 ? mid : y+step
    if (bottom>top) ops.push(draw.rect([stop-1,top,2,bottom-top],c.selected ? paper : blue))
    dot(stop,mid,5,ink)
    dot(stop,mid,3,c.selected ? blue : paper)
    return chip(c,4,y,w-8,step,rounded(w-8,step,2),"#00000000",
      ink,c.selected ? paper : blue, 12+c.width/2)
  })
  const paged = s.hasPrev || s.hasNext
  return withPreedit(s,w,<box w={w} h={h}>
    <imeFrame frameWidth={w} frameHeight={h+top}/>
    {art(w,h,ops)}
    {tiles}
    {scroll && <imeRegion key="scroll" pin={{left:4,top:5}} w={w-8} h={rows*step}>
      <col key="stations" w={w-8} h={rows*step} scrollY scrollX clip>
        {s.items.map(c => <row key={c.id} w={required-8} h={step} px={12} shrink={false} center
          fill={c.selected ? blue : paper} onPress={()=>ime.select(c)}>
          {labels(c,s.showComment,c.selected ? yellow : blue,c.selected ? paper : blue)}
        </row>)}
      </col>
    </imeRegion>}
    {sticker("rail.png",5,stub+4,w-10,48)}
    {paged && <imeRegion key="pager" pin={{left:w-64,top:stub+19}} w={58} h={30}>
      <row w={58} h={30} radius={4} fill={blue}>
        <box w={29} h={30} center disabled={!s.hasPrev} onPress={()=>ime.page("prev")}>
          <text size={20} color={s.hasPrev ? paper : "#819ADA"}>‹</text>
        </box>
        <box w={29} h={30} center disabled={!s.hasNext} onPress={()=>ime.page("next")}>
          <text size={20} color={s.hasNext ? paper : "#819ADA"}>›</text>
        </box>
      </row>
    </imeRegion>}
  </box>)
})
