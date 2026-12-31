import {art, chip, draw, ime, rounded, theme} from "../../sdk/sdk"
import type {DrawOp} from "../../sdk/sdk"

const ink = "#363027", vermilion = "#A8331E"
export default theme(s => {
  const step = 34
  const w = s.items.reduce((n,c) => Math.max(n,Math.ceil(c.width)+59),124)
  const rows = Math.min(9,s.items.length), bottom = 7+step*rows
  const paged = s.hasPrev || s.hasNext, h = bottom+(paged ? 35 : 8)
  const ops: DrawOp[] = [
    draw.roundedRect([2,3,w-4,h-4],8,"#30251622"),
    draw.roundedRect([1,1,w-2,h-4],8,"#C7BDAA"),
    draw.roundedRect([2,2,w-4,h-6],7,"#FFFDF5")
  ]
  const scroll = rows<s.items.length
  const words = scroll ? [] : s.items.map((c,i) => {
    const top = 7+i*step
    if (c.selected) {
      ops.push(draw.rect([4,top,w-8,step],"#F6ECD8"),
        draw.fill([[12,top+4],[27,top+4],[27,top+30],[19.5,top+26],[12,top+30]],vermilion))
    }
    return chip(c,4,top,w-8,step,rounded(w-8,step,3),"#00000000",
      c.selected ? vermilion : ink, c.selected ? "#FFFFFF" : "#796D5C",
      15.5+(c.width-c.numberWidth)/2)
  })
  if (paged) ops.push(draw.rect([12,bottom,w-24,1],"#DDD2BF"))
  return <box w={w} h={h}>
    <imeFrame frameWidth={w} frameHeight={h}/>
    {art(w,h,ops)}
    {words}
    {scroll && <imeRegion key="list" pin={{left:4,top:7}} w={w-8} h={rows*step}>
      <col w={w-8} h={rows*step} scrollY clip>
        {s.items.map(c => <row key={c.id} w={w-8} h={step} shrink={false} align="center"
          fill={c.selected ? "#F6ECD8" : "#FFFDF5"} onPress={()=>ime.select(c)}>
          <box w={32} h={step} center><text size={12} color={vermilion}>{c.ordinal}</text></box>
          <text size={18} color={c.selected ? vermilion : ink}>{c.label}</text>
        </row>)}
      </col>
    </imeRegion>}
    {paged && <imeRegion key="page" pin={{left:5,top:bottom}} w={w-10} h={30}>
      <row w={w-10} h={30} center>
        <box center w={38} h={30} disabled={!s.hasPrev} onPress={()=>ime.page("prev")}>
          <text size={18} color={s.hasPrev ? ink : "#B4AEA3"}>‹</text>
        </box>
        <box center w={w-86} h={30}><text size={12} color="#736859">{s.page}</text></box>
        <box center w={38} h={30} disabled={!s.hasNext} onPress={()=>ime.page("next")}>
          <text size={18} color={s.hasNext ? ink : "#B4AEA3"}>›</text>
        </box>
      </row>
    </imeRegion>}
  </box>
})
