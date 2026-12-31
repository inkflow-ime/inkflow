import {art, chip, collection, candidateStrip, draw, ime, rounded, sticker} from "../../sdk/sdk"
import type {DrawOp} from "../../sdk/sdk"

export default collection(s => {
  const widths = s.items.map(c => Math.ceil(c.width)+34)
  const span = widths.reduce((a,b) => a+b, 0)
  const paged = s.hasPrev || s.hasNext
  const body = Math.max(100, span+16)
  const w = body+(paged ? 60 : 0)
  if (s.height<64 || w>s.maxWidth || s.items.some(c=>c.tileHeight>32)) {
    return candidateStrip(s, {
      background:"#E7F8FF", selected:"#B6E5FF", hover:"#C7EDFF",
      text:"#174778", active:"#103764", secondary:"#447099", radius:16
    })
  }
  const edge = Math.min(52,Math.floor((w-36)/2))
  let x = Math.floor((body-span)/2)
  let lens: JSX.Element | undefined
  const shadow: DrawOp[] = []
  const items = s.items.map((c,i) => {
    const width = widths[i], left = x
    x += width
    if (c.selected) {
      for (let r = 0; r < 8; r++) {
        shadow.push(draw.roundedRect([left+13-r,34,width-26+2*r,20+r],10+r/2,"#0A76CE0C"))
      }
      // Keep both specular highlights round when a phrase widens the lens.
      const cap = Math.min(33,Math.floor((width+3)/2))
      lens = <box key="lens" pin={{left:left-2,top:2}} w={width+4} h={52}>
        {sticker("lens-left.png",0,0,cap,52)}
        {sticker("lens.png",cap,0,width+4-2*cap,52)}
        {sticker("lens-right.png",width+4-cap,0,cap,52)}
      </box>
    }
    return chip(c,left,4,width,48,rounded(width,48,24),"#00000000",
      c.selected ? "#FFFFFF" : "#091D40", c.selected ? "#FFFFFF" : "#3969A7")
  })
  return <box w={w} h={s.height}>
    <imeFrame frameWidth={w}/>
    {art(w,s.height,shadow)}
    <box key="glass" pin={{left:0,top:0}} w={w} h={64}>
      {sticker("left.png",0,0,edge,64)}
      {sticker("glass.png",edge,0,w-2*edge-12,64)}
      {sticker("drops.png",w-edge-12,0,edge+12,64)}
    </box>
    {lens}
    {items}
    {paged && <imeRegion key="page" pin={{left:body-8,top:10}} w={56} h={36}>
      <row w={56} h={36}>
        <box center w={28} h={36} disabled={!s.hasPrev} onPress={()=>ime.page("prev")}>
          <text size={21} color={s.hasPrev ? "#174778" : "#8CA9C7"}>‹</text>
        </box>
        <box center w={28} h={36} disabled={!s.hasNext} onPress={()=>ime.page("next")}>
          <text size={21} color={s.hasNext ? "#174778" : "#8CA9C7"}>›</text>
        </box>
      </row>
    </imeRegion>}
  </box>
})
