import {art, chip, collection, candidateStrip, draw, ime, path, rounded, sticker} from "../../sdk/sdk"
import type {DrawOp} from "../../sdk/sdk"

function comet(left:number, right:number): DrawOp[] {
  const x = right, y = 77, mid = (left+right)/2
  return [
    draw.fillPath([path.moveTo([left,81]),path.quadTo([mid,82],[x,y]),
      path.quadTo([mid,84],[left,81]),path.close()],"#FFD579"),
    draw.roundedRect([x-7,y-7,14,14],7,"#FFAC2910"),
    draw.roundedRect([x-5,y-5,10,10],5,"#FFAC2920"),
    draw.roundedRect([x-3,y-3,6,6],3,"#FFBA3570"),
    draw.fill([[x,y-6],[x+1,y-1],[x+6,y],[x+1,y+1],
      [x,y+6],[x-1,y+1],[x-6,y],[x-1,y-1]],"#FFF4B7")
  ]
}

export default collection(s => {
  const paged = s.hasPrev || s.hasNext
  const inset = 170+(paged ? 52 : 0)
  const labels = s.items.reduce((n,c) => n+Math.ceil(c.width), 0)
  const gap = Math.min(27,Math.floor((s.maxWidth-inset-labels)/Math.max(1,s.items.length)))
  const span = labels+gap*s.items.length
  const w = Math.max(298,span+inset)
  if (gap<8 || s.height<106 || w>s.maxWidth || s.items.some(c=>c.tileHeight>36)) {
    return candidateStrip(s, {
      background:"#092C44", selected:"#205871", hover:"#30738D",
      text:"#FFF9EE", active:"#FFE4A0", secondary:"#9EE8F2", radius:6
    })
  }
  let x = 30+Math.floor((w-span-inset)/2)
  let star: DrawOp[] = []
  const items = s.items.map(c => {
    const width = Math.ceil(c.width)+gap, left = x
    x += width
    if (c.selected) star = comet(left+12, x-7)
    return chip(c,left,47,width,38,rounded(width,38,6),"#00000000",
      c.selected ? "#FFE4A0" : "#FFF9EE", "#9EE8F2")
  })
  return <box w={w} h={s.height}>
    <imeFrame frameWidth={w}/>
    <box key="ocean" pin={{left:0,top:0}} w={w} h={106}>
      {sticker("reef.png",0,0,50,106)}
      {sticker(w < 420 ? "inlet.png" : "waves.png",50,0,w-233,106)}
      {sticker("whale.png",w-183,0,183,106)}
    </box>
    {art(w,s.height,star)}
    {items}
    {paged && <imeRegion key="page" pin={{left:x,top:48}} w={52} h={36}>
      <row w={52} h={36}>
        <box center w={26} h={36} disabled={!s.hasPrev} onPress={()=>ime.page("prev")}>
          <text size={21} color={s.hasPrev ? "#AEF3FC" : "#467383"}>‹</text>
        </box>
        <box center w={26} h={36} disabled={!s.hasNext} onPress={()=>ime.page("next")}>
          <text size={21} color={s.hasNext ? "#AEF3FC" : "#467383"}>›</text>
        </box>
      </row>
    </imeRegion>}
  </box>
})
