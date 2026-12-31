import {collection, candidateStrip, pagerWidth,pager,art,draw,rounded,chip,sticker} from "../../sdk/sdk"
import type {Frame} from "../../sdk/sdk"

// The original DeepSeek mascot is by Dejavu Moe. See manifest.json.
let previous="", lastLength=-1, lastPage=-1, lastChoice=-1
let actionAt=-1, left=false
let interval=0, samples=0, rushPhase=-1

function stroke(now:number,length:number){
  const gap=now-actionAt
  left=!left
  if(previous!=="typing" || length<=lastLength || gap<=0 || gap>400){
    interval=0
    samples=0
    rushPhase=-1
  }else{
    // Advance with the old tempo before adjusting it, so fast inputs don't
    // keep restarting the animation on its first frame.
    if(rushPhase>=0)rushPhase=(rushPhase+2*gap/Math.max(100,interval))%4
    interval=samples===0?gap:interval*0.55+gap*0.45
    samples++
    if(gap>220 || interval>165)rushPhase=-1
    else if(rushPhase<0 && samples>=3 && interval<=125)rushPhase=left?0:2
  }
  actionAt=now
  lastLength=length
}

function typing(age:number){
  if(rushPhase>=0 && age<260){
    const frame=Math.floor(rushPhase+2*age/Math.max(100,interval))%4
    return "rush-"+frame
  }
  const lift=interval===0?120:Math.max(45,Math.min(160,interval*0.45))
  return age<lift?(left?"type-left":"type-right"):"type-down"
}

function resting(ms:number){
  if(ms<1000)return "type-down"
  if(ms<3000)return "watch-0"
  if(ms<8000){
    // A slow tail flick, interrupted by a short blink.
    const t=(ms-3000)%2600
    if(t>=1750 && t<1880)return "blink"
    if(t>=1620 && t<2010)return "idle-low"
    return t<850 || t>2220?"idle-up":"idle-mid"
  }
  const t=(ms-8000)%5000
  if(t<1000 || t>4750)return "sleepy"
  if(t<1350 || t>4400)return "nod"
  return t>=2500 && t<3360?"yawn":"asleep"
}

function pose(s:Frame){
  // Track only timing and indices. Repaints must not postpone sleep.
  const now=Math.round(s.seconds*1000)
  if(actionAt<0 || now<actionAt)actionAt=now
  if(s.activity==="typing"){
    if(previous!=="typing" || lastLength!==s.preedit.length || now-actionAt>650){
      stroke(now,s.preedit.length)
    }
  }else if(s.activity==="selecting"){
    const choice=s.items.find(c=>c.selected)?.ordinal??-1
    if(previous!=="selecting" || lastPage!==s.page || lastChoice!==choice){
      actionAt=now
      lastPage=s.page
      lastChoice=choice
    }
  }
  previous=s.activity
  const age=now-actionAt
  if(s.activity==="selecting")return age<200?"think-0":"think-1"
  if(s.activity==="typing")return typing(age)
  return resting(age)
}

export default collection(s=>{
  const top=59
  let x=6
  const tiles=s.items.map(c=>{
    const left=x, w=Math.ceil(c.width)+22
    x+=w+1
    return chip(c,left,top+5,w,36,rounded(w,36,7),
      c.selected?"#DBEBFF":"#00000000",c.selected?"#163D95":"#172442",
      c.selected?"#205ED0":"#587DB6")
  })
  const width=Math.max(96,x+5)
  if (s.height<106 || width+pagerWidth(s)>s.maxWidth || s.items.some(c=>c.tileHeight>34)) {
    return candidateStrip(s, {
      background:"#F8FBFF", selected:"#DBEBFF", hover:"#E5F0FF",
      text:"#172442", active:"#163D95", secondary:"#587DB6", radius:7
    })
  }
  return <box w={width} h={s.height}>
    {pager(s,width)}
    {art(width,s.height,[
      draw.roundedRect([1,top+2,width-2,46],10,"#364C782C"),
      draw.roundedRect([0,top,width,46],10,"#B5C9E5"),
      draw.roundedRect([1,top+1,width-2,44],9,"#F8FBFF"),
      draw.roundedRect([width-68,top,48,2],1,"#7BAAF0")
    ])}
    {sticker(pose(s)+".png",width-74,0,64,64)}
    {tiles}
  </box>
})
