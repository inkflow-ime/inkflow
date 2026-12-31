import {theme, ime, pager, pagerWidth, labels, preeditLine, withPreedit} from "../../sdk/sdk"

export default theme(s => {
  const width = Math.min(s.maxWidth - pagerWidth(s), 850,
    16 + s.items.reduce((n,c) => n + Math.ceil(c.width) + 30, 0)
       + s.actions.reduce((n,a) => n + a.width + 24, 0))
  const height = s.height - preeditLine(s)
  return withPreedit(s,s.maxWidth,<box w={s.maxWidth} h={height}>
    {pager({...s,height},width)}
    <imeRegion w={width} h={height}>
      <row key="items" w={width} h={height} scrollX clip pad={8} radius={15}
           border="#CFD8D5" borderWidth={1} fill="#FFFFFF">
        {s.items.map(c =>
          <row key={c.id} center gap={7} w={Math.ceil(c.width)+30} h={Math.max(1,height-16)}
               radius={10} fill={c.selected?"#1D6254":"#FFFFFF"}
               hover="#548778" pressScale={0.97} onPress={()=>ime.select(c)}>
            {labels(c,s.showComment,c.selected?"#FFFFFF":"#17282A",c.selected?"#B9F4D9":"#687B73")}
          </row>
        )}
        {s.actions.map(a =>
          <box key={"action_"+a.id} px={12} center h={44} radius={10}
               hover="#DBEEE9" onPress={()=>ime.dispatch(a.id)}>
            <text size={16} color="#1D6254">{a.label}</text>
          </box>
        )}
      </row>
    </imeRegion>
  </box>)
})
