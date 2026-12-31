import { collection, candidateStrip, pagerWidth,pager, art, draw, chip, rounded, arc } from "../../sdk/sdk"
import type { DrawOp, Point } from "../../sdk/sdk"

// Three ridgelines surround a line of gently bobbing porcelain pendants.
export default collection(s => {
  const widths = s.items.map(c => Math.max(80, Math.ceil(c.width) + 25))
  let w = 24
  for (const width of widths) w += width + 8
  if (s.height<148 || w+pagerWidth(s)>s.maxWidth || s.items.some(c=>c.tileHeight>42)) {
    return candidateStrip(s, {
      background:"#E2F3EA", selected:"#16564F", hover:"#87C9C4",
      text:"#174940", active:"#FFF9DC", secondary:"#C69754", radius:18
    })
  }
  const h = s.height, clock = s.seconds * 1.45, ops: DrawOp[] = []
  const disc = (cx:number, cy:number, r:number, color:("#F1B582"|"#FFF6CE"|"#F6D391")) =>
    draw.roundedRect([cx-r,cy-r,r*2,r*2], r, color)
  ops.push(draw.roundedRect([4,12,w-8,h-15],23,"#0D473421"))
  ops.push(draw.roundedRect([3,9,w-6,h-16],23,"#559484"))
  ops.push(draw.roundedRect([4,10,w-8,h-18],22,"#E2F3EA"))
  ops.push(disc(w*.77,38,20,"#F1B582"),disc(w*.77,38,16,"#FFF6CE"))
  for (let i=0;i<6;i++) {
    const px=(w*.13+i*w*.15+Math.sin(clock*.3+i)*7)
    ops.push(draw.roundedRect([px-18,20+i%3*7,36,2],1,"#FFFFFFCF"))
  }
  for (let i=0;i<3;i++) {
    const sea:Point[] = []
    for (let j=0;j<=68;j++) {
      const x=5+j*(w-10)/68, t=j/68
      const a=10*Math.sin(t*11+2*i)+7*Math.sin(t*28+3*i)+3*Math.cos(t*48+i)
      sea.push([x,60+i*25+a+Math.sin(clock+t*12+i)*1.5])
    }
    sea.push([w-5,118],...arc(w-26,118,21,0,Math.PI/2,10),
      ...arc(26,118,21,Math.PI/2,Math.PI,10))
    ops.push(draw.fill(sea,i===0?"#B6DACD":i===1?"#77B4A9":"#327F78"))
  }
  for (let i=0;i<3;i++){
    const x=w*(.17+i*.063),y=30+i%2*6
    ops.push(draw.stroke([[x-5,y-2],[x,y+1],[x+4,y-3]],1.3,"#316D62"))
  }
  let x=12
  const candidates=s.items.map((c,i)=>{
    const left=x, width=widths[i], mid=left+width/2
    x+=width+8
    const y=55+Math.round(7*Math.sin(i*1.9+clock*.75))-(c.selected?10:0)
    ops.push(draw.roundedRect([left,y+4,width,48],20,"#0B50482E"))
    ops.push(draw.roundedRect([left-1,y-1,width+2,50],21,c.selected?"#EEC477":"#699E8B"))
    ops.push(draw.roundedRect([left,y,width,48],20,c.selected?"#16564F":"#FFFDF2"))
    if(c.selected){
      ops.push(draw.fill([[mid-10,y+46],[mid,y+58],[mid+10,y+46]],"#16564F"))
      ops.push(disc(mid,y+62,2.8,"#F6D391"))
    }
    ops.push(draw.line([mid-18,125],[mid+18,125],1.7,"round","#A0DACB"))
    ops.push(draw.line([mid-6,130],[mid+7,130],1,"round","#CAE7CF"))
    return chip(c,left,y,width,48,rounded(width,48,20),"#FFFFFF00",
      c.selected?"#FFF9DC":"#174940",c.selected?"#FFE1A1":"#679387")
  })
  return <box w={w} h={h}>{pager(s,w)}{art(w,h,ops)}{candidates}</box>
})
