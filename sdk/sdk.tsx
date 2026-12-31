import {command,call,surface,frame} from "@inkflow"
import {path,draw} from "./graphics"
import type {Ink,DrawOp,PathOp,Point} from "./graphics"
export {path,draw,surface}
export type {Ink,DrawOp,PathOp,Point}
export type Candidate = Readonly<{
  text:string,selectLabel:string,label:string,comment:string,source:string,
  commentWidth:number,commentHeight:number,numberWidth:number,numberHeight:number,tileHeight:number,
  id:string,ordinal:number,width:number,textWidth:number,height:number,baseline:number,selected:boolean
}>
export type Action = Readonly<{id:string,key:string,label:string,width:number,height:number}>
export type Frame = Readonly<{
  direction:"auto"|"ltr"|"rtl",language:string,
  sequence:number,compositionVersion:number,canRecode:boolean,continuation:string,selectKeys:string,expanded:boolean,composing:boolean,raw:string,caret:number,rawCaret:number,selection:readonly [number,number],displaySelection:readonly [number,number],
  commitPreview:string,task:boolean,overlay:string,level:number,status:string,pending:boolean,actions:readonly Action[],
  showComment:boolean,preeditWidth:number,preeditHeight:number,
  items:readonly Candidate[],preedit:string,page:number,seconds:number,height:number,maxWidth:number,
  platform:string,hasPrev:boolean,hasNext:boolean,
  activity:"typing"|"selecting"|"idle"
}>
export const ime = {
  select(item:Candidate) { command("select:"+item.id) },
  page(direction:"prev"|"next") { command("page:"+direction) },
  cancel() { command("cancel:") },
  commit(text:string) { command("commit:"+text) },
  dispatch(name:string, body="") { command("dispatch:"+name+"\n"+body) }
}
export const services = {call}
type View = (frame:Frame,ui:JSX.View)=>JSX.Element
export function theme(view:View, views:Record<string,View>={}){
  let state:Frame
  frame.Connect((value:Frame)=>{state=value})
  const module:Record<string,Function> = {
    render(ui:JSX.View){return view(state,ui)}
  }
  for(const name of Object.keys(views)){
    if(name==="render") throw new Error("Reserved view name")
    module[name]=(ui:JSX.View)=>views[name](state,ui)
  }
  return module
}

// Optional controls for the bundled artwork. Other views may place page actions anywhere.
export function pagerWidth(s:Frame){
  if(!s.hasPrev && !s.hasNext) return 0
  return Math.min(68,Math.floor(s.maxWidth/2))
}
export function pager(s:Frame, width:number){
  const reserved=pagerWidth(s)
  if(!reserved || width+reserved>s.maxWidth) return <imeFrame frameWidth={width}/>
  const gap=Math.min(4,Math.floor(reserved/8)), w=reserved-gap
  const h=Math.min(32,s.height), size=Math.max(1,Math.min(20,h,w/2))
  return <imeRegion pin={{left:width+gap,top:Math.round((s.height-h)/2)}} w={w} h={h}>
    <imeFrame frameWidth={width+reserved}/>
    <row w={w} h={h} fill="#25262A" radius={11}>
      <box center w={w/2} h={h} disabled={!s.hasPrev} hover="#505560" radius={10} onPress={()=>ime.page("prev")}>
        <text color={s.hasPrev?"#FFFFFF":"#858893"} size={size}>‹</text>
      </box>
      <box center w={w/2} h={h} disabled={!s.hasNext} hover="#505560" radius={10} onPress={()=>ime.page("next")}>
        <text color={s.hasNext?"#FFFFFF":"#858893"} size={size}>›</text>
      </box>
    </row>
  </imeRegion>
}

// A theme can place this line itself or reserve it above its artwork.
export function preeditLine(s:Frame){
  if(!s.preeditHeight) return 0
  const top=s.preeditHeight+10
  const label=s.items.reduce((h,c)=>Math.max(h,c.tileHeight),1)
  return top+label<=s.height?top:0
}
export function withPreedit(s:Frame,width:number,body:JSX.Element){
  const top=preeditLine(s)
  if(!top) return body
  const w=Math.min(width,s.preeditWidth+24)
  return <box w={width} h={s.height}>
    <row w={w} h={top-2} px={12} align="center" fill="#20242C" radius={8} clip>
      <imeText part="preedit" value={s.preedit} color="#FFFFFF" truncate/>
    </row>
    <box pin={{left:0,top}} w={width} h={s.height-top}>{body}</box>
  </box>
}
export function labels(c:Candidate,showComment:boolean,ink:Ink,secondary:Ink){
  return <row center gap={7}>
    <imeText part="number" value={c.selectLabel || String(c.ordinal)} color={secondary}/>
    <imeText part="candidate" value={c.label} color={ink}/>
    {showComment && c.comment && <imeText part="comment" value={c.comment} color={secondary}/>}
  </row>
}

// Preserve every page and its state. Only the theme can measure its artwork.
export function collection(view:(frame:Frame)=>JSX.Element){
  return theme(frame=>{
    const top=preeditLine(frame)
    return withPreedit(frame,frame.maxWidth,view(top?{...frame,height:frame.height-top}:frame))
  })
}

export type StripStyle = Readonly<{
  background:Ink, selected:Ink, hover:Ink, text:Ink, active:Ink, secondary:Ink, radius:number
}>

// Optional scrollable list. Keep paging outside the clipped viewport.
export function candidateStrip(s:Frame,style:StripStyle){
  const label=s.items.reduce((h,c)=>Math.max(h,c.tileHeight),1)
  const gap=4, pad=Math.max(0,Math.min(4,Math.floor((s.height-label)/2))), inset=10
  const needed=Math.max(1,s.items.reduce((n,c)=>n+Math.ceil(c.width)+2*inset+gap,2*pad-gap))
  const width=Math.min(needed,s.maxWidth-pagerWidth(s))
  return <box w={width} h={s.height}>
    {pager(s,width)}
    <imeRegion key="overflow" w={width} h={s.height}>
      <row key="list" w={width} h={s.height} scrollX clip gap={gap} pad={pad} fill={style.background} radius={style.radius}>
        {s.items.map(c=><box key={c.id} center px={inset} radius={style.radius} shrink={false}
          fill={c.selected?style.selected:style.background} hover={style.hover} onPress={()=>ime.select(c)}>
          {labels(c,s.showComment,c.selected?style.active:style.text,style.secondary)}
        </box>)}
      </row>
    </imeRegion>
  </box>
}
export function rounded(w:number,h:number,r:number):PathOp[]{
  return [path.moveTo([r,0]),path.lineTo([w-r,0]),path.quadTo([w,0],[w,r]),path.lineTo([w,h-r]),
    path.quadTo([w,h],[w-r,h]),path.lineTo([r,h]),path.quadTo([0,h],[0,h-r]),path.lineTo([0,r]),
    path.quadTo([0,0],[r,0]),path.close()]
}
// Optical label placement on a free-form path, used by illustrated themes.
export function chip(c:Candidate,x:number,y:number,w:number,h:number,outline:PathOp[],
    paint:Ink,ink:Ink,numberInk:Ink,labelX=w/2,labelY=h/2){
  return <imeChip key={c.id} candidateId={c.id} pin={{left:x,top:y}}
    onPress={()=>ime.select(c)} tileWidth={w} tileHeight={h} labelX={labelX} labelY={labelY}
    outlinePath={outline} paint={paint} ink={ink} numberInk={numberInk}/>
}
export function art(w:number,h:number,ops:DrawOp[]){
  return <imeCanvas key="artwork" w={w} h={h} pin={{left:0,top:0}} ops={ops}/>
}
export function point(x:number,y:number,r:number,angle:number):Point {
  return [x+r*Math.cos(angle),y+r*Math.sin(angle)]
}
export function arc(x:number,y:number,r:number,start:number,end:number,n=28):Point[]{
  const pts:Point[]=[]
  for(let i=0;i<=n;i++)pts.push(point(x,y,r,start+(end-start)*i/n))
  return pts
}

// Images live in the current theme's assets/ directory. They never create hit regions.
export function sticker(name:string,x:number,y:number,w:number,h:number,opacity=1){
  return <imeSticker assetName={name} pin={{left:x,top:y}} imageWidth={w} imageHeight={h} opacity={opacity}/>
}

// Repeated names hold a pose. Pass elapsed time relative to an event for a one-shot.
export function animation(seconds:number,frames:readonly string[],fps:number,
                          x:number,y:number,w:number,h:number,loop=true){
  if(!frames.length || !(fps>0 && Number.isFinite(fps))) throw new Error("E_ANIMATION")
  const tick=Math.floor(Math.max(0,seconds)*fps)
  return sticker(frames[loop?tick%frames.length:Math.min(tick,frames.length-1)],x,y,w,h)
}
