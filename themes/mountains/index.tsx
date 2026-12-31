import {art, chip, collection, candidateStrip, pagerWidth, draw, pager, rounded, sticker} from "../../sdk/sdk"
import type {DrawOp} from "../../sdk/sdk"

export default collection(s => {
  const widths = s.items.map(c => Math.ceil(c.width)+27)
  const span = widths.reduce((a,b) => a+b, 0)
  const w = Math.max(256, span+86)
  if (s.height<104 || w+pagerWidth(s)>s.maxWidth || s.items.some(c=>c.tileHeight>32)) {
    return candidateStrip(s, {
      background:"#FFF6DF", selected:"#FFD5AC", hover:"#FFE8BE",
      text:"#142F1C", active:"#992B12", secondary:"#795331", radius:5
    })
  }
  let x = 21+Math.floor((w-span-86)/2)
  const marks: DrawOp[] = []
  const items = s.items.map((c,i) => {
    const width = widths[i], left = x
    x += width
    if (c.selected) {
      const m = left+width/2+6
      marks.push(draw.fill([[m-10,76],[m-2,73],[m-5,68],[m+2,70],[m+5,69],
        [m+9,70],[m+5,72],[m+1,77],[m,74],[m-8,79],[m-4,75]], "#A1381B"))
    }
    return chip(c, left, 41, width, 36, rounded(width,36,5), "#00000000",
      c.selected ? "#992B12" : "#142F1C", c.selected ? "#A1381B" : "#455331", width/2, 16)
  })
  // Only the mountain range stretches. Keep the pine and rolled ends intact.
  return <box w={w} h={s.height}>
    {pager(s,w)}
    <box key="backdrop" pin={{left:0,top:0}} w={w} h={s.height}>
      {sticker("mist.png",0,0,45,104)}
      {sticker("ridge.png",45,0,w-109,104)}
      {sticker("pine.png",w-64,0,64,104)}
    </box>
    {art(w,s.height,marks)}
    {items}
  </box>
})
