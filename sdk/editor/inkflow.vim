" Selection, bounded continuation context or an explicitly watched buffer.
" The editor keeps the write lock and validates the half-open UTF-8 range.
let s:generation = 0
let s:root = expand('<sfile>:p:h:h:h')
let s:config = s:root . (has('win32') ? '/InkFlow-CLI.exe' : '/lib/inkflow-cli')

function! s:snapshot(insert) abort
  if &encoding !=# 'utf-8' || &buftype !=# '' || !&modifiable || &readonly || &binary
    throw 'InkFlow: buffer unavailable'
  endif
  if a:insert == 2
    if line2byte(line('$')) + strlen(getline('$')) > 65537
      throw 'InkFlow: watched buffer exceeds 64 KiB'
    endif
    return {'app':'vim','target':[win_getid(),bufnr(),b:changedtick,1,0,line('$'),strlen(getline('$'))],
          \ 'text':join(getline(1,'$'),"\n")}
  endif
  let left = getpos(a:insert ? '.' : "'<")
  let right = a:insert ? left : getpos("'>")
  if (!a:insert && index(['v', 'V'], visualmode()) < 0) || left[1] == 0 ||
        \ left[1] > right[1] || right[1] > line('$') || left[3] || right[3] ||
        \ right[1]-left[1] > 65536
    throw 'InkFlow: invalid selection'
  endif
  let whole = !a:insert && visualmode() ==# 'V'
  let first = left[1]
  let last = right[1]
  let start = whole ? 0 : left[2] - 1
  let stop = whole ? strlen(getline(last)) : right[2] - 1
  if !whole && (a:insert || &selection !=# 'exclusive')
    let stop += strlen(matchstr(strpart(getline(last), stop), '^.'))
  endif
  if a:insert | let start = stop | endif
  if start < 0 || start > strlen(getline(first)) || stop > strlen(getline(last)) ||
        \ (first == last && (stop < start || (!a:insert && stop == start)))
    throw 'InkFlow: invalid range'
  endif
  let lines = getline(first,last)
  let lines[-1] = strpart(lines[-1],0,stop)
  let lines[0] = strpart(lines[0],start)
  if !empty(filter(copy(lines), 'v:val =~# "[\r\n]"'))
    throw 'InkFlow: unsupported buffer data'
  endif
  let text = join(lines,"\n")
  if strlen(text)>65536 | throw 'InkFlow: selection too large' | endif
  return {'app':'vim','target':[win_getid(),bufnr(),b:changedtick,first,start,last,stop],'text':text}
endfunction

function! s:proposal(request) abort
  let response = system(shellescape(s:config) . ' selection', json_encode(a:request))
  if v:shell_error | throw 'InkFlow: unavailable or expired proposal' | endif
  return json_decode(response)
endfunction

function! s:invalidate() abort
  let s:generation += 1
  if exists('b:inkflow_job') && job_status(b:inkflow_job) ==# 'run'
    call job_stop(b:inkflow_job)
  endif
  unlet! b:inkflow_edit b:inkflow_job
endfunction

function! s:suggest(insert, args, event) abort
  call s:invalidate()
  let choice = str2nr(matchstr(a:args, '^[0-7]\ze\%(\s\|$\)'))
  let instruction = substitute(a:args, '^[0-7]\%(\s\+\|$\)', '', '')
  let source = s:snapshot(a:insert)
  let caret = getpos('.')
  let workflow = deepcopy(get(b:,'inkflow_workflow',{}))
  let workflow.event = a:event
  if a:insert == 1
    let n = min([8192,max([0,get(b:,'inkflow_context_chars',2048)])])
    let line = source.target[3]
    let prefix = strpart(getline(line),0,source.target[4])
    while n && line > 1 && strchars(prefix) < n
      let line -= 1
      let prefix = getline(line) . "\n" . prefix
    endwhile
    let workflow.before = strcharpart(prefix,max([0,strchars(prefix)-n]))
  endif
  let request = extend(copy(source),{'choice':choice,'instruction':instruction,'workflow':workflow})
  if !empty(get(workflow,'jobs',[])) || a:event ==# 'change'
    if !has('job') | throw 'InkFlow: Vim job support required' | endif
    let b:inkflow_job = job_start([s:config,'selection'], {'in_io':'pipe','out_mode':'nl',
          \ 'out_cb':function('s:received',[s:generation,source,caret,a:insert]),
          \ 'err_cb':function('s:error',[s:generation])})
    if job_status(b:inkflow_job) ==# 'fail' | throw 'InkFlow: cannot start editor command' | endif
    let channel = job_getchannel(b:inkflow_job)
    call ch_sendraw(channel,json_encode(request))
    call ch_close_in(channel)
  else
    call s:show(source,caret,a:insert,s:proposal(request))
  endif
endfunction

function! s:error(generation,channel,message) abort
  if a:generation == s:generation | echom 'InkFlow: unavailable or expired proposal' | endif
endfunction

function! s:received(generation,source,caret,insert,channel,message) abort
  if a:generation != s:generation || a:source.target[2] != b:changedtick | return | endif
  call s:show(a:source,a:caret,a:insert,json_decode(a:message))
endfunction

function! s:show(source,caret,insert,proposed) abort
  let [source,caret,proposed] = [a:source,a:caret,a:proposed]
  if source !=# s:snapshot(a:insert) || caret != getpos('.') | return | endif
  let lines = []
  for item in proposed.notes
    call add(lines, '[' . item.provider . '] ' . item.note)
  endfor
  for item in proposed.alternatives
    call add(lines, 'Choice ' . item.choice . '  [' . item.provider . '] ' . item.text)
  endfor
  if !empty(proposed.skipped) | call add(lines, 'InkFlow skipped ' . join(proposed.skipped, ', ')) | endif
  if source.text ==# proposed.after
    call add(lines, 'InkFlow: no changes')
  else
    let b:inkflow_edit = [source, proposed, caret, a:insert]
    call add(lines, source.text . ' → ' . proposed.after . '  [' . join(proposed.providers, ', ') . ']')
  endif
  echo join(lines, "\n")
endfunction

function! s:accept(choice) abort
  if !exists('b:inkflow_edit') | throw 'InkFlow: no proposal' | endif
  let [source, proposed, caret, insert] = b:inkflow_edit
  unlet b:inkflow_edit
  if source !=# s:snapshot(insert) || caret != getpos('.') | throw 'InkFlow: stale selection' | endif
  let checked = s:proposal(extend(copy(source), {'preview':proposed}))
  if source !=# s:snapshot(insert) || caret != getpos('.') || checked !=# proposed || checked.after =~# "\r"
    throw 'InkFlow: selection changed'
  endif
  if !empty(a:choice)
    let number = str2nr(a:choice)
    if !checked.independent || number < 1 || number > len(checked.alternatives)
      throw 'InkFlow: invalid independent choice'
    endif
    let checked.after = checked.alternatives[number-1].text
    if checked.after =~# "\r" | throw 'InkFlow: invalid line ending' | endif
  endif
  let [first, start, last, stop] = source.target[3:]
  let replacement = strpart(getline(first),0,start) . checked.after . strpart(getline(last),stop)
  let lines = empty(replacement) ? [''] : split(replacement,"\n",1)
  let old = last-first+1
  let tick = b:changedtick
  try
    if setline(first, lines[0 : min([old,len(lines)])-1]) | throw 'InkFlow: edit refused' | endif
    if len(lines) != old
      undojoin
      if len(lines) > old
        if append(last,lines[old:]) | throw 'InkFlow: insertion refused' | endif
      elseif deletebufline(bufnr(), first+len(lines), last)
        throw 'InkFlow: deletion refused'
      endif
    endif
  catch
    if b:changedtick != tick | silent undo | endif
    throw 'InkFlow: could not apply preview'
  endtry
endfunction

function! s:watch(event) abort
  if !get(b:,'inkflow_watch',0) || !&modifiable || &readonly || &binary || &buftype !=# '' | return | endif
  if a:event ==# 'change' && get(b:,'inkflow_tick',-1) == b:changedtick | return | endif
  let b:inkflow_tick = b:changedtick
  try
    call s:suggest(2,'',a:event)
  catch
    echom 'InkFlow: document check unavailable'
  endtry
endfunction

function! s:toggle(enabled) abort
  if a:enabled && empty(get(get(b:,'inkflow_workflow',{}),'providers',[]))
    throw 'InkFlow: select providers before watching this buffer'
  endif
  call s:invalidate()
  let b:inkflow_watch = a:enabled
  let b:inkflow_tick = b:changedtick
endfunction

command! -bang InkFlowWatch call <SID>toggle(!<bang>0)
command! -range -nargs=* InkFlowSuggest call <SID>suggest(0,<q-args>,'manual')
command! -nargs=* InkFlowContinue call <SID>suggest(1,<q-args>,'manual')
command! -nargs=? InkFlowAccept call <SID>accept(<q-args>)
command! InkFlowReject call <SID>invalidate()
augroup inkflow_selection
  autocmd!
  autocmd BufLeave,WinLeave,FocusLost * call <SID>invalidate()
  autocmd CursorHold,CursorHoldI * call <SID>watch('change')
  autocmd BufWritePre * call <SID>watch('before_save')
augroup END
