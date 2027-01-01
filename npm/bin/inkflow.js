#!/usr/bin/env node
import { createHash, createPublicKey, verify } from 'node:crypto'
import { spawn } from 'node:child_process'
import { createReadStream, createWriteStream, existsSync, lstatSync, readFileSync } from 'node:fs'
import { mkdtemp, rm, copyFile } from 'node:fs/promises'
import { join, dirname, isAbsolute } from 'node:path'
import { tmpdir, homedir } from 'node:os'
import { fileURLToPath } from 'node:url'
import { pipeline } from 'node:stream/promises'

const win = process.platform === 'win32'
const pkg = dirname(dirname(fileURLToPath(import.meta.url)))
const args = process.argv.slice(2)
const [action, ...flags] = args
const root = win ? join(process.env.ProgramW6432 || process.env.ProgramFiles || 'C:\\Program Files', 'InkFlow')
  : join(process.env.XDG_DATA_HOME || join(homedir(),'.local/share'), 'inkflow')
const cli = join(root, win ? 'InkFlow-CLI.exe' : 'lib/inkflow-cli')
const platform = win ? 'windows' : 'linux'
let stage='inspect'
let release={}
const json = data => console.log(JSON.stringify({ok:true, data:{operation:action,stage,...release,...data}}))
function fail(code, next, field = 'installation') {
  throw Object.assign(new Error(code), {problem:{operation:action,stage,...release,status:code,code,field,next}})
}
const read = name => readFileSync(join(pkg,name))
function manifest() {
  const raw = read('release.json')
  const key = createPublicKey({key:read('release.pub'),format:'der',type:'spki'})
  if (!verify(null,raw,key,read('release.json.sig'))) fail('invalid_signature','Reinstall the official launcher.')
  const m = JSON.parse(raw)
  if (m.schema!==1 || m.version!==JSON.parse(read('package.json')).version) fail('invalid_release','Check the package version.')
  return m
}
function version(v) {
  const m = /^(\d+)\.(\d+)\.(\d+)(?:-beta\.(\d+))?$/.exec(v)
  if (!m) fail('invalid_version','Check the installation record.')
  return m.slice(1).map(x=>Number(x??65535))
}
function compare(a,b) {
  const bv = version(b)
  return version(a).map((x,i)=>x-bv[i]).find(x=>x) || 0
}
function installed() {
  if (!isAbsolute(root)) fail('invalid_root','Use an absolute data directory.')
  if (!existsSync(root)) return null
  const file=join(root,'installation.json')
  if (lstatSync(root).isSymbolicLink() || !existsSync(file) || !lstatSync(file).isFile())
    fail('unmanaged','Preserve this installation and verify its owner.')
  const r=JSON.parse(readFileSync(file,'utf8').replace(/^\uFEFF/,''))
  if(r.product!=='inkflow-ime'||r.platform!==platform||(!win&&r.root!==root)) fail('unmanaged','Check installation ownership.')
  version(r.version)
  return r
}
function run(file, argv, native=false) {
  return new Promise((resolve,reject)=>{
    const p = spawn(file,argv,{shell:false,stdio:native?'inherit':['inherit',2,2]})
    const forward = sig=>p.kill(sig)
    const interrupt=()=>forward('SIGINT'), terminate=()=>forward('SIGTERM')
    process.once('SIGINT',interrupt)
    process.once('SIGTERM',terminate)
    p.on('error',reject)
    p.once('close',(status,signal)=>{
      process.off('SIGINT',interrupt)
      process.off('SIGTERM',terminate)
      if(signal && native && !win) process.kill(process.pid,signal)
      resolve(status??1)
    })
  })
}
async function download(url,path,asset) {
  const signal=AbortSignal.timeout(300000)
  for(let n=0;n<6;n++) {
    if(url.protocol!=='https:' || !['github.com','release-assets.githubusercontent.com','objects.githubusercontent.com'].includes(url.host))
      fail('redirect_rejected','Download from GitHub Releases.')
    const response=await fetch(url,{redirect:'manual',signal})
    if([301,302,303,307,308].includes(response.status)){
      url=new URL(response.headers.get('location'),url)
      await response.body?.cancel()
      continue
    }
    if(!response.ok) fail('download_failed','Retry or supply --file from this release.')
    let size=0
    await pipeline(response.body,async function* (stream){
      for await(const chunk of stream){
        if((size+=chunk.length)>asset.size) fail('invalid_size','Discard this package.')
        yield chunk
      }
    },createWriteStream(path,{flags:'wx',mode:0o600}))
    return
  }
  fail('redirect_limit','Download the release manually.')
}
async function install(dir,m,asset,file) {
  stage='verify'
  if(!asset||asset.arch!=='x86_64'||!Number.isSafeInteger(asset.size)||asset.size<1||asset.size>1073741824||
     asset.file!=='InkFlow-'+m.version+(win?'-Windows11-x64-Setup.exe':'-Ubuntu26.04-x86_64.tar.gz'))
    fail('invalid_release','Use the original platform package.')
  const path=join(dir,asset.file)
  if(file){
    if(!lstatSync(file).isFile()||lstatSync(file).size!==asset.size)fail('invalid_package','Use the matching original file.','file')
    await copyFile(file,path)
  }else{
    await download(new URL('https://github.com/inkflow-ime/inkflow/releases/download/v'+m.version+'/'+asset.file),path,asset)
  }
  const hash=createHash('sha256')
  for await(const chunk of createReadStream(path)) hash.update(chunk)
  if(lstatSync(path).size!==asset.size||hash.digest('hex')!==asset.sha256)fail('checksum_mismatch','Download the unmodified file again.')
  if(win){
    if(asset.publisher){
      const ps=join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe')
      const code='$s=Get-AuthenticodeSignature -LiteralPath $env:INKFLOW_SETUP; if($s.Status -ne "Valid" -or $s.SignerCertificate.Thumbprint -ne $env:INKFLOW_PUBLISHER){exit 1}'
      process.env.INKFLOW_SETUP=path
      process.env.INKFLOW_PUBLISHER=asset.publisher
      if(await run(ps,['-NoProfile','-NonInteractive','-Command',code])) fail('signature_mismatch','Verify the Windows publisher.')
    }else if(m.channel==='beta')console.error('InkFlow beta: unsigned Windows preview')
    else fail('unsigned','Use a signed Windows release.')
    stage='install'
    return run(path,[])
  }
  const extract=`import sys,tarfile
with tarfile.open(sys.argv[1],"r:gz") as f:
 total=0
 for item in f:
  total+=item.size
  if not (item.isfile() or item.isdir()) or total>2**31: raise ValueError("invalid archive")
  f.extract(item,sys.argv[2],filter="data")`
  if(await run('/usr/bin/python3',['-I','-c',extract,path,dir]))fail('extract_failed','Check Python 3.12+ and package integrity.')
  stage='install'
  return run('/bin/bash',[join(dir,asset.file.slice(0,-7),'install.sh'),...flags.filter(x=>x==='--ibus'||x==='--yes')])
}
async function main(){
  if(!['linux','win32'].includes(process.platform)||process.arch!=='x64')fail('unsupported_platform','Use Ubuntu 26.04 or Windows 11 x64.')
  const local=installed()
  if(!['install','update','uninstall'].includes(action)){
    if(!local)fail('not_installed','Run install first.')
    if(!action||action==='selection'||(action.startsWith('-')&&!['--version','--help'].includes(action)))fail('invalid_request','Use --help for public commands.')
    process.exitCode=await run(cli,args,true)
    return
  }
  let file
  for(let i=0;i<flags.length;i++){
    const f=flags[i]
    if(f==='--yes'||(action==='update'&&f==='--check')||(!win&&action==='install'&&f==='--ibus'))continue
    if(f==='--file'&&action!=='uninstall'&&flags[i+1]&&!flags[i+1].startsWith('-')){file=flags[++i];continue}
    fail('invalid_request','Check flags for this command.','arguments')
  }
  if(action==='uninstall'&&!local)return json({status:'not_installed'})
  if(action==='update'&&!local)fail('not_installed','Run install first.')
  const m=manifest()
  const cmp=local?compare(m.version,local.version):1
  const target={installed:local?.version??null,launcher:m.version,target:m.version,channel:m.channel}
  release=target
  const identity=()=>lstatSync(join(root,'installation.json'),{bigint:true}).ino
  const original=local?identity():null
  if(flags.includes('--check'))return json({...target,update_available:cmp>0,can_update:cmp>0?null:false,blockers:cmp<0?['downgrade']:[]})
  if(action!=='uninstall'&&cmp<0)fail('downgrade','Select a newer release.')
  const dir=await mkdtemp(join(tmpdir(),'inkflow-'))
  try {
    let result
    if(action==='uninstall'){
      stage='uninstall'
      if(win){
        const copy=join(dir,'Uninstall.exe')
        await copyFile(join(root,'Uninstall.exe'),copy)
        result=await run(copy,['_?='+root])
      }else result=await run('/bin/bash',[join(root,'uninstall.sh'),...flags])
    } else result=await install(dir,m,m.assets[platform],file)
    if(result!==0){
      const status=({75:'busy',76:'cancelled',77:'rolled_back',78:'recovery_required',1223:'cancelled',1602:'cancelled',3010:'restart_required'})[result]||'action_required'
      fail(status,'Review installer messages. Resolve dependencies or close applications before retrying with the full package.')
    }
    stage='verify_installation'
    const after=installed()
    if(action==='uninstall'?after!==null:after?.version!==m.version)fail('incomplete','Check the installed version and retry.')
    if(win){
      const ps=join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe')
      const verify=String.raw`
        $ErrorActionPreference='Stop'
        $root=Join-Path $env:ProgramFiles 'InkFlow'
        $key='HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\InkFlow'
        $cls='HKLM:\SOFTWARE\Classes\CLSID\{C7A8AEF9-02D6-48DC-B361-3E5467784F14}\InprocServer32'
        $wow=$cls.Replace('\Classes\CLSID\', '\Classes\WOW6432Node\CLSID\')
        if ($env:INKFLOW_EXPECTED_VERSION) {
          $reg=Get-ItemProperty $key
          if ($reg.DisplayVersion -ne $env:INKFLOW_EXPECTED_VERSION -or $reg.InstallLocation -ne $root -or
            (Get-Item -LiteralPath $cls).GetValue('') -ne "$root\InkFlow-TIP.dll" -or
            (Get-Item -LiteralPath $wow).GetValue('') -ne "$root\x86\InkFlow-TIP.dll") {exit 1}
        } elseif ((Test-Path $key) -or (Test-Path $cls) -or (Test-Path $wow)) {exit 1}`
      process.env.INKFLOW_EXPECTED_VERSION=after?.version||''
      if(await run(ps,['-NoProfile','-NonInteractive','-Command',verify]))
        fail('recovery_required','Review both Windows input service registrations. Retry with the complete installer.')
    }
    const unchanged=after && original!==null && original===identity() && cmp===0
    json({status:unchanged?'already_installed':'success',installed:after?.version??null,frontend:after?.frontend,
          input_verified:false,next:after?'Select InkFlow and verify input.':null})
  }finally{await rm(dir,{recursive:true,force:true})}
}
main().catch(e=>{
  console.error(JSON.stringify({ok:false,error:e.problem||{operation:action,stage,...release,status:'failed',code:'launcher_failed',field:e.code||'installation',next:'Check access, network and the installation record.'}}))
  process.exitCode=1
})
