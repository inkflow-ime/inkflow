import {art, chip, collection, candidateStrip, draw, ime, rounded} from "../../sdk/sdk"
import type {DrawOp} from "../../sdk/sdk"

export default collection(s => {
  const shadows: DrawOp[] = []
  let x = 2
  const words = s.items.map(c => {
    const left = x, w = Math.ceil(c.width)+27
    x += w+5
    shadows.push(draw.roundedRect([left-1,4,w+2,38],19,"#263E521C"),
      draw.roundedRect([left-1,2,w+2,38],19,c.selected ? "#254CDA" : "#C1CBE4"))
    return chip(c,left,3,w,36,rounded(w,36,18),
      c.selected ? "#3156DC" : "#F4F7FF",
      c.selected ? "#FFFFFF" : "#253351", c.selected ? "#E2EAFF" : "#58698F")
  })
  const paged = s.hasPrev || s.hasNext
  const width = Math.max(1,x-3)+(paged ? 65 : 0)
  if (s.height<44 || width>s.maxWidth || s.items.some(c=>c.tileHeight>34)) {
    return candidateStrip(s, {
      background:"#F4F7FF", selected:"#3156DC", hover:"#B6CAFF",
      text:"#253351", active:"#FFFFFF", secondary:"#7991CD", radius:18
    })
  }
  return <box w={width} h={s.height}>
    <imeFrame frameWidth={width}/>
    {art(width,s.height,shadows)}
    {words}
    {paged && <imeRegion key="page" pin={{left:x,top:3}} w={60} h={36}>
      <row w={60} h={36} radius={18} fill="#E3EBFF" border="#BDCAE6" borderWidth={1}>
        <box center w={30} h={36} disabled={!s.hasPrev} onPress={()=>ime.page("prev")}>
          <text size={20} color={s.hasPrev ? "#284ABC" : "#98A7C7"}>‹</text>
        </box>
        <box center w={30} h={36} disabled={!s.hasNext} onPress={()=>ime.page("next")}>
          <text size={20} color={s.hasNext ? "#284ABC" : "#98A7C7"}>›</text>
        </box>
      </row>
    </imeRegion>}
  </box>
})
