// SPDX-License-Identifier: GPL-3.0-or-later
function valid(r) {
    return r && [r.x,r.y,r.width,r.height].every(Number.isFinite) &&
        r.width >= 0 && r.height >= 0;
}

// env.toStage wraps Meta.Window.protocol_to_stage_rect. env.actor is in stage units.
// Only the adapter for the known frontend selects the mode.
export function stageRect(a, env) {
    if (!a || !env.matched || !valid(a.rect)) return null;
    let r = {...a.rect};
    const positive = x => Number.isFinite(x) && x > 0;
    const scale = (b,k) => ({
        x:b.x*k, y:b.y*k, width:b.width*k, height:b.height*k,
    });
    const absolute = a.mode === 'absolute-protocol';
    if (!absolute && !['ibus-relative','fcitx-relative-v2'].includes(a.mode))
        return null;
    if (a.mode === 'fcitx-relative-v2') {
        if (!positive(a.scale) || !positive(env.shellScale)) return null;
        r = scale(r, env.shellScale / a.scale);
    }
    r = env.toStage(r);
    if (!valid(r)) return null;
    if (absolute) return r;
    if (!env.actor) return null;
    if (a.mode === 'ibus-relative') {
        if (!positive(env.resourceScale)) return null;
        r = scale(r, 1 / env.resourceScale);
    }
    r.x += env.actor.x; r.y += env.actor.y;
    return valid(r) ? r : null;
}

// Caller selects the work area intersecting the caret. Return null to request reflow.
export function place(r, work, size, gap=4) {
    if (!valid(r) || !valid(work) || !size || !Number.isFinite(gap) || gap<0) return null;
    const {width:w,height:h} = size;
    if (![w,h].every(Number.isFinite) || w<=0 || h<=0 || w>work.width || h>work.height)
        return null;
    const right=work.x+work.width, bottom=work.y+work.height;
    if (r.x+r.width<work.x || r.x>=right || r.y+r.height<work.y || r.y>=bottom)
        return null;
    const x=Math.max(work.x, Math.min(r.x, right-w));
    const below=r.y+r.height+gap, above=r.y-h-gap;
    if (below+h<=bottom) return {x,y:below,side:'below'};
    if (above>=work.y) return {x,y:above,side:'above'};
    return null;
}
