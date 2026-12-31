declare module "@ime/metrics" { export function measureText(text: string, size: number): { readonly width: number, readonly height: number } }
// Rune TSX built-ins and InkFlow's surface-specific host nodes.
declare namespace JSX {
  interface Element { readonly __rune: unique symbol }
  interface ElementChildrenAttribute { children: {} }
  type Pin = { left?: number, top?: number, right?: number, bottom?: number }
  type Size = number | "full" | `${number}%`
  type Child = Element | readonly Child[] | false | null | undefined | string
  type UiEvent = {
    kind:string,key?:string,entered?:boolean,shift?:boolean,alt?:boolean,mod?:boolean,
    x?:number,y?:number,dx?:number,dy?:number,fx?:number,fy?:number,
    maxX?:number,maxY?:number,first?:number,last?:number,href?:string,
    phase?:"down"|"move"|"up",cancelled?:boolean
  }
  type Handler = (event:UiEvent)=>void
  type View = {
    dark:boolean, reducedMotion:boolean,
    Memo(key:string,version:string|number,build:()=>Element):Element
  }
  type BoxBase = {
    key?:string|number, w?:Size, h?:Size, minW?:number,minH?:number,maxW?:number,maxH?:number,
    pin?:Pin, radius?:number, fill?:string, opacity?:number, grow?:number, shrink?:boolean,
    pad?:number,px?:number,py?:number,pt?:number,pr?:number,pb?:number,pl?:number,
    m?:number,mx?:number,my?:number,mt?:number,mr?:number,mb?:number,ml?:number,
    align?:"start"|"center"|"end"|"stretch",justify?:"start"|"center"|"end"|"between",
    gap?:number,center?:boolean,wrap?:boolean,cols?:number,aspect?:number,
    hover?:string,press?:string,border?:string,borderWidth?:number,clip?:boolean|number,
    scrollX?:boolean,scrollY?:boolean,stickBottom?:boolean,hoverGroup?:boolean,hoverGroupColor?:string,
    revealOnHover?:boolean,hoverTransition?:number|"default"|"instant",corners?:object,
    selected?:boolean,disabled?:boolean,focusable?:boolean,menuTrigger?:boolean,
    help?:string,helpSide?:string,helpOpen?:boolean,role?:string,label?:string,cursor?:string,
    pressScale?:number,scale?:number,rotate?:number,origin?:{x:number,y:number},offset?:{x:number,y:number},
    pressOffset?:{x:number,y:number},outline?:string,outlineWidth?:number,raise?:number,
    enter?:string,exit?:string,layout?:boolean,dragAxis?:"x"|"y",bounce?:string|number,loop?:string,
    gradient?:readonly string[],angle?:number,radial?:boolean,cx?:number,cy?:number,
    onPress?:Handler,onMiddlePress?:Handler,onHover?:Handler,onDrag?:Handler,onLink?:Handler,onScroll?:Handler
  }
  type Container = BoxBase & { children?:Child }
  type TextStyle = BoxBase & {
    color?:string,size?:number,weight?:number|string,lineHeight?:number,tracking?:number,
    mono?:boolean,tabular?:boolean,noWrap?:boolean,truncate?:boolean,fadeOut?:boolean,
    maxLines?:number,selectable?:boolean,textAlign?:string,dir?:string,matched?:string,matchedCrop?:boolean
  }
  type RichItem = string | {text:string,bold?:boolean,italic?:boolean,underline?:boolean,strike?:boolean,href?:string,color?:string}
  type List = BoxBase & {
    count:number,estimatedRowHeight:number,version:number|string,renderRow:(i:number)=>Element,
    rowKey?:(i:number)=>string,scrollToIndex?:number,onVisibleRows?:Handler
  }
  interface IntrinsicElements {
    row:Container
    col:Container
    box:Container
    spacer:BoxBase
    text:TextStyle & {children?:string|number|readonly (string|number)[]}
    rich:TextStyle & {children?:readonly RichItem[]}
    virtualList:List
    imeFrame:{frameWidth:number,frameHeight?:number}
    imeWindowRegion:Container & {mode?:"drag"|"titlebar"|"client"|"threshold"|import("@inkflow").ResizeEdge}
    imeSurface:Container & {worker:string,output?:string,fit?:"contain"|"cover"|"stretch"}
    imeShader:Container & {shader:string,entryPoint?:string,uniforms?:readonly number[],
      textures?:readonly (string|{asset:string,fit?:"stretch"|"fit"|"fill"})[],
      clock?:boolean,pending?:"unshaded"|"hidden"}
    imeRegion:Container & {onSecondary?:Handler}
    imeSticker:BoxBase & {assetName:string,imageWidth:number,imageHeight:number}
    imeText:BoxBase & {part:"candidate"|"number"|"preedit"|"comment",value:string,color:string,fontFamily?:string,fontSize?:number,weight?:number,tracking?:number,truncate?:boolean}
    imeChip:BoxBase & {candidateId:string,tileWidth:number,tileHeight:number,outlinePath:readonly import("./graphics").PathOp[],paint:import("./graphics").Ink,ink:import("./graphics").Ink,numberInk?:import("./graphics").Ink,labelX?:number,labelY?:number}
    imeCanvas: BoxBase & { ops: readonly import("./graphics").DrawOp[] }
    imePathText: BoxBase & { value: string, size: number, ink: import("./graphics").Ink, curve: readonly import("./graphics").PathOp[] }
  }
}
declare module "@rune/ui" {
  export function imeWindowRegion(props:JSX.IntrinsicElements["imeWindowRegion"],children?:JSX.Element|readonly JSX.Element[]):JSX.Element
  export function imeSurface(props:JSX.IntrinsicElements["imeSurface"]):JSX.Element
  export function imeShader(props:JSX.IntrinsicElements["imeShader"],children?:JSX.Element|readonly JSX.Element[]):JSX.Element
  export function row(props:JSX.BoxBase,children:JSX.Child[]):JSX.Element
  export function col(props:JSX.BoxBase,children:JSX.Child[]):JSX.Element
  export function box(props:JSX.BoxBase,children:JSX.Child[]):JSX.Element
  export function spacer(props?:JSX.BoxBase):JSX.Element
  export function text(content:string,props?:JSX.TextStyle):JSX.Element
  export function rich(items:JSX.RichItem[],props?:JSX.TextStyle):JSX.Element
  export function virtualList(props:JSX.List):JSX.Element
}
declare module "@inkflow" {
  interface Signal<T> { Connect(callback:(value:T)=>void):unknown }
  export const input:Signal<import("./sdk").Frame>
  export const frame:Signal<import("./sdk").Frame>
  export const key:Signal<{window:string,key:string,shift:boolean,ctrl:boolean,alt:boolean,logo:boolean}>
  export type ResizeEdge = "n"|"s"|"e"|"w"|"ne"|"nw"|"se"|"sw"
  export type InputRect = readonly [number,number,number,number]
  type Pair = readonly [number,number]
  type Backdrop = "none"|"mica"|"micaAlt"|"acrylic"|"blur"
  type Scheme = "system"|"light"|"dark"
  type Anchor = "topLeft"|"top"|"topRight"|"left"|"center"|"right"|"bottomLeft"|"bottom"|"bottomRight"
  export interface NativeWindow {
    centered?:boolean, backdrop?:Backdrop, colorScheme?:Scheme, resizeAnchor?:Anchor
    surface:string, title?:string, width:number, height:number
    transparent?:boolean, borderless?:boolean, opacity?:number, clickThrough?:boolean
    inputRegions?:readonly InputRect[], alwaysOnTop?:boolean, visible?:boolean, resizable?:boolean
    position?:Pair, minSize?:Pair, maxSize?:Pair, physicalSize?:Pair, aspectRatio?:Pair
    openInactive?:boolean, noActivate?:boolean, skipTaskbar?:boolean, toolWindow?:boolean
    undecoratedShadow?:boolean, keepRunning?:boolean
  }
  export interface WindowState {
    backend:string, ready:boolean, closed:boolean, focused:boolean|null, visible:boolean|null
    minimized:boolean|null, maximized:boolean|null, fullscreen:boolean|null, borderless:boolean|null
    resizable:boolean|null, opacity:number, scale:number|null, size:Pair|null, position:Pair|null
    regionsApplied?:boolean|null
    desktop:null|{status:"pending"|"applied"|"constrained"|"unavailable",position?:Pair,above?:boolean,skipTaskbar?:boolean}
  }
  export const windowEvent:Signal<{window:string,type:"focus"|"visibility",value:boolean}>
  export function window(name:string, action:"displays"):Array<{position:Pair,size:Pair,primary:boolean,scale:number}>
  export function window(name:string, action:"backdrop",value:Backdrop):void
  export function window(name:string, action:"colorScheme",value:Scheme):void
  export function window(name:string, action:"resizeAnchor",value:Anchor):void
  export function window(name:string, action:"state"):WindowState
  export function window(name:string, action:"open"|"show"|"hide"|"close"|"focus"|"center"|"drag"):void
  export function window(name:string, action:"dragResize",edge:ResizeEdge):void
  export function window(name:string, action:"title",title:string):void
  export function window(name:string, action:"opacity",alpha:number):void
  export function window(name:string, action:"position"|"resize"|"resizeInstant",x:number,y:number):void
  export function window(name:string, action:"aspectRatio",...args:[]|[number,number]):void
  export function window(name:string, action:"sizeLimits",...args:[]|[number,number]|[number,number,number,number]|[null,null,number,number]):void
  export function window(name:string, action:"alwaysOnTop"|"clickThrough"|"transparent"|"borderless"|"resizable"|"minimized"|"maximized"|"fullscreen",on:boolean):void
  export function window(name:string, action:"inputRegions",regions:readonly InputRect[]|null):void
  export const close:Signal<void>
  export function surface(name:string):void
  export const message:Signal<string>
  export function post(body:string):void
  export function command(value:string):void
  export function call(service:string,body:string):Promise<string>
}
