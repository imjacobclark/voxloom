import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { AudioLines, BookOpen, ExternalLink, RefreshCw, Search, CircleCheck, CircleAlert, Clock3, Activity, LayoutDashboard, ListMusic, Plus, ArrowRight, Settings, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Dialog, DialogContent, DialogTitle, DialogDescription } from '@/components/ui/dialog'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import './index.css'

const root = document.getElementById('root')
const needsAuth = root.dataset.authRequired === 'true'
const linkdingEnabled = root.dataset.linkdingEnabled === 'true'
const states = ['queued', 'discovered', 'extracting', 'generating', 'validating', 'publishing', 'failed', 'completed', 'cancelled']
const running = ['extracting', 'generating', 'validating', 'publishing']
function currentRun(data) {
  if (!['running','failed'].includes(data.reset?.state)) return data
  return {...data,jobs:[],media:[],imports:{...data.imports,entries:data.imports.entries.map(item=>({...item,jobs:[],media:[]}))}}
}
const turboRecommendations = [
  ['anthropic/claude-opus-5.6','Frontier reasoning and nuanced long-form writing'],
  ['google/gemini-4-carbon','Frontier reasoning across long, technical sources'],
  ['anthropic/claude-sonnet-5.6','Strong editorial synthesis at a lower premium price'],
  ['qwen/qwen4-max','Flagship Qwen for difficult research and structured dialogue'],
  ['minimax/minimax-m4','Large reasoning model for complex source synthesis'],
  ['moonshotai/kimi-k3.2-flash','Fast long-context synthesis'],
  ['deepseek/deepseek-v4.1-flash-1214','Efficient technical reasoning and transcript drafting'],
  ['qwen/qwen4-35b-a3b','Excellent value for high-volume regeneration'],
]
const dollar = value => new Intl.NumberFormat('en-US', {style:'currency',currency:'USD',maximumFractionDigits:4}).format(value)
const currency = value => new Intl.NumberFormat('en-US', {style:'currency',currency:'USD'}).format(value)
const generationModes = [
  {value:'local',label:'All local',description:'Local research, transcripts and Fish S2 Pro speech on Saturn.'},
  {value:'hybrid',label:'Hybrid',description:'OpenRouter research and transcripts, local Fish S2 Pro speech.'},
  {value:'turbo',label:'All OpenRouter',description:'OpenRouter research, transcripts and Fish S2 Pro speech.'},
]
const modeLabel = value => generationModes.find(mode=>mode.value===value)?.label || 'All local'
const modeRange = (cost,mode) => mode==='local'?[0,0]:mode==='hybrid'?[cost.language_low_usd,cost.language_high_usd]:[cost.low_usd,cost.high_usd]
const costRange = ([low,high]) => low==null||high==null?'—':low===high?currency(low):`${currency(low)} – ${currency(high)}`
function ModeSelect({value,onChange,defaultMode,disabled=false,label='Generation mode'}) {
  const effective = value||defaultMode||'local'
  return <div className="space-y-1.5"><label className="block space-y-1 text-sm font-medium">{label}<select className="block h-10 w-full max-w-80 rounded-md border bg-background px-3 text-sm" value={value} onChange={e=>onChange(e.target.value)} disabled={disabled}>{defaultMode&&<option value="">Library default · {modeLabel(defaultMode)}</option>}{generationModes.map(mode=><option key={mode.value} value={mode.value}>{mode.label}</option>)}</select></label><p className="text-sm text-muted-foreground">{generationModes.find(mode=>mode.value===effective)?.description}</p></div>
}
const profiles = [['auto','Automatic'],['brief','Brief'],['deep_dive','Deep dive'],['technical','Technical'],['critique','Critique'],['debate','Debate'],['documentary','Documentary'],['chapter_companion','Chapter companion'],['fiction','Fiction']]
function ProductionOptions({value, onChange, defaults, inherited=false}) {
  const set=(key,field)=>onChange({...value,[key]:field||null})
  return <div className="grid gap-3 sm:grid-cols-2"><label className="space-y-1 text-sm font-medium">Podcast profile<select className="block h-10 w-full rounded-md border bg-background px-3 text-sm" value={value.profile||''} onChange={e=>set('profile',e.target.value)}>{inherited&&<option value="">Library default · {defaults?.profile||'auto'}</option>}{profiles.map(([id,label])=><option key={id} value={id}>{label}</option>)}</select></label><label className="space-y-1 text-sm font-medium">Length<select className="block h-10 w-full rounded-md border bg-background px-3 text-sm" value={value.length||''} onChange={e=>set('length',e.target.value)}>{inherited&&<option value="">Library default · {defaults?.length||'standard'}</option>}<option value="short">Short</option><option value="standard">Standard</option><option value="long">Extended</option></select></label><label className="space-y-1 text-sm font-medium">Audience<Input maxLength={200} value={value.audience||''} placeholder={defaults?.audience||'Curious informed listeners'} onChange={e=>set('audience',e.target.value)}/></label><label className="space-y-1 text-sm font-medium">Editorial focus<Input maxLength={1000} value={value.focus||''} placeholder={defaults?.focus||'Source-grounded insights'} onChange={e=>set('focus',e.target.value)}/></label></div>
}
function ProductionSettings({defaults,onSave,busy}) {
  const [value,setValue]=useState({profile:defaults?.profile||'auto',length:defaults?.length||'standard',audience:defaults?.audience||'',focus:defaults?.focus||''})
  return <Card><CardHeader><CardTitle>Podcast editorial defaults</CardTitle></CardHeader><CardContent className="space-y-3"><ProductionOptions value={value} onChange={setValue}/><Button disabled={busy} onClick={()=>onSave(value)}>Save editorial defaults</Button></CardContent></Card>
}

function IntakeMode({mode,setMode,model,setModel,editorial,setEditorial,defaultMode,defaultModel,defaultEditorial,models,estimate,text,outputs,title=''}) {
  const effectiveMode = mode||defaultMode
  const selected = models.find(candidate=>candidate.id===(model||defaultModel))
  const selectedEditorial = models.find(candidate=>candidate.id===(editorial||defaultEditorial))
  const bytes = text==null?null:new TextEncoder().encode(text).length
  const audio = outputs==='both'||outputs==='audiobook'
  const podcast = outputs==='both'||outputs==='podcast'
  const tokens = (bytes||0)/3.5
  const input = (selected?.input_per_million||0)/1e6
  const output = (selected?.output_per_million||0)/1e6
  const editorialInput = (selectedEditorial?.input_per_million||0)/1e6
  const editorialOutput = (selectedEditorial?.output_per_million||0)/1e6
  const speech = (estimate?.speech_per_million_bytes||0)/1e6
  const [lowMinutes, highMinutes, segments] = /lean|programming|proof|mathemat|calculus|transformer|rust|software|engineering|type theory|computer|algorithm/i.test(title)?[20,40,9]:/novel|stories|fiction/i.test(title)?[20,30,7]:/history|memoir|biography/i.test(title)?[25,45,9]:bytes>=12000?[25,40,8]:[3,5,3]
  const podcastFactor = podcast?segments/8:0
  const language = [tokens*1.3*input+tokens*.12*output+podcastFactor*(25000*editorialInput+10000*editorialOutput),tokens*3*input+tokens*.5*output+podcastFactor*(100000*editorialInput+35000*editorialOutput)]
  const cost = effectiveMode==='local'?[0,0]:effectiveMode==='hybrid'?language:language.map((amount,index)=>amount+((audio?bytes:0)+(podcast?(index?highMinutes*1050:lowMinutes*750):0))*speech)
  return <div className="mt-3 space-y-3 rounded-lg border p-3"><ModeSelect value={mode} onChange={setMode} defaultMode={defaultMode}/>{effectiveMode!=='local'&&<label className="block space-y-1 text-sm font-medium">Research model<select className="block h-10 w-full rounded-md border bg-background px-3 text-sm" value={model} onChange={e=>setModel(e.target.value)}><option value="">Library default · {defaultModel}</option>{models.map(candidate=><option value={candidate.id} key={candidate.id}>{candidate.name} · {dollar(candidate.input_per_million)} / {dollar(candidate.output_per_million)} per 1M</option>)}</select></label>}{effectiveMode!=='local'&&<label className="block space-y-1 text-sm font-medium">Editorial model<select className="block h-10 w-full rounded-md border bg-background px-3 text-sm" value={editorial} onChange={e=>setEditorial(e.target.value)}><option value="">Library default · {defaultEditorial}</option>{models.map(candidate=><option value={candidate.id} key={candidate.id}>{candidate.name} · {dollar(candidate.input_per_million)} / {dollar(candidate.output_per_million)} per 1M</option>)}</select></label>}{effectiveMode==='local' ?<p className="text-sm font-medium">$0.00 OpenRouter charges</p>:bytes==null?<p className="text-xs text-muted-foreground">Cost depends on extracted page length. {effectiveMode==='turbo'&&estimate?.speech_per_million_bytes?`Fish speech costs ${currency(estimate.speech_per_million_bytes)} per million UTF-8 bytes.`:''}</p>:selected&&selectedEditorial&&bytes>0&&(effectiveMode==='hybrid'||speech>0)?<p className="text-sm font-medium">Estimated OpenRouter cost {costRange(cost)}</p>:null}</div>
}

function TurboModels({ models, selected, selectedEditorial, estimate, busy, error, onSelect, onEditorial, onEstimate }) {
  const [search, setSearch] = useState('')
  const [sort, setSort] = useState('suitability')
  const [all, setAll] = useState(false)
  const [estimateMode, setEstimateMode] = useState('hybrid')
  const ranking = new Map(turboRecommendations.map(([id,reason],index)=>[id,{rank:index+1,reason}]))
  const rows = models.filter(model=>(all||search||ranking.has(model.id)||model.id===selected||model.id===selectedEditorial)&&`${model.name} ${model.id}`.toLowerCase().includes(search.toLowerCase())).sort((a,b)=>{
    if(sort==='input')return a.input_per_million-b.input_per_million
    if(sort==='output')return a.output_per_million-b.output_per_million
    if(sort==='total')return (modeRange(a,estimateMode)[1]??Infinity)-(modeRange(b,estimateMode)[1]??Infinity)
    return (ranking.get(a.id)?.rank??999)-(ranking.get(b.id)?.rank??999)||a.name.localeCompare(b.name)
  })
  return <Card className="gap-4 py-5"><CardHeader><CardTitle className="text-lg">OpenRouter production models</CardTitle><p className="text-sm text-muted-foreground">Ranked by expected suitability for research and spoken dialogue. This is a curated assessment, not a measured Voxloom benchmark. OpenRouter prices are live.</p></CardHeader><CardContent className="space-y-4">
    <div className="flex flex-wrap items-center justify-between gap-3"><div><p className="text-sm text-muted-foreground">Research model</p><p className="font-medium break-all">{selected}</p><p className="text-sm text-muted-foreground mt-2">Editorial model</p><p className="font-medium break-all">{selectedEditorial}</p></div><Button variant="outline" onClick={onEstimate} disabled={estimate?.state==='running'}>{estimate?.state==='running'?'Measuring library…':estimate?.state==='completed'?'Recalculate library cost':'Estimate library cost'}</Button></div>
    {estimate?.state==='running'&&<p role="status" className="text-sm text-muted-foreground">{estimate.message||'Preparing estimate'} · {estimate.measured+estimate.missing} / {estimate.books||'…'}</p>}
    <ModeSelect value={estimateMode} onChange={setEstimateMode} label="Compare estimates for"/>
    {estimate?.state==='completed'&&<div className="space-y-2 rounded-lg border p-3" role="status"><p className="text-sm text-muted-foreground">Measured {estimate.measured} of {estimate.books} sources.{!estimate.budget_version&&" Recalculate to include chapter-specific podcast lengths."}{estimate.missing?` ${estimate.missing} sources could not be measured.`:''}</p><div className="grid gap-3 sm:grid-cols-3">{generationModes.map(mode=><div key={mode.value}><p className="text-sm text-muted-foreground">{mode.label}</p><p className="font-semibold tabular-nums">{costRange(modeRange(estimate,mode.value))}</p></div>)}</div><p className="text-xs text-muted-foreground">Cloud Fish speech: {currency(estimate.audiobook_usd)} audiobook narration, {costRange([estimate.podcast_low_usd,estimate.podcast_high_usd])} podcasts. Hybrid and all local have no cloud speech charge. Listed model prices include current provider promotions; routing and cache hits can change actual charges.</p></div>}
    {error&&<p role="alert" className="text-sm text-destructive">{error}</p>}
    <div className="flex flex-wrap gap-2"><Input aria-label="Search models" placeholder="Search OpenRouter models" className="sm:w-64" value={search} onChange={e=>setSearch(e.target.value)}/><select aria-label="Sort models" className="h-10 rounded-md border bg-background px-3 text-sm" value={sort} onChange={e=>setSort(e.target.value)}><option value="suitability">Suitability</option><option value="input">Lowest input price</option><option value="output">Lowest output price</option><option value="total">Lowest library estimate</option></select><Button variant="outline" onClick={()=>setAll(!all)}>{all?'Recommended models':'All compatible models'}</Button></div>
    <Table className="content-table"><TableHeader><TableRow><TableHead>Model</TableHead><TableHead>Input / 1M</TableHead><TableHead>Output / 1M</TableHead><TableHead>Language cost</TableHead><TableHead>{modeLabel(estimateMode)} estimate</TableHead><TableHead/></TableRow></TableHeader><TableBody>{rows.slice(0,all||search?100:10).map(model=><TableRow key={model.id}><TableCell className="whitespace-normal"><span className="font-medium">{model.name}</span>{ranking.has(model.id)&&<p className="text-xs text-muted-foreground mt-1">{ranking.get(model.id).rank}. {ranking.get(model.id).reason}</p>}</TableCell><TableCell data-label="Input / 1M">{dollar(model.input_per_million)}{model.cache_read_per_million!=null&&<p className="text-xs text-muted-foreground">Cached {dollar(model.cache_read_per_million)}</p>}</TableCell><TableCell data-label="Output / 1M">{dollar(model.output_per_million)}</TableCell><TableCell data-label="Language cost">{costRange([model.language_low_usd,model.language_high_usd])}</TableCell><TableCell data-label={`${modeLabel(estimateMode)} estimate`}>{costRange(modeRange(model,estimateMode))}</TableCell><TableCell><Button size="sm" variant={model.id===selected?'secondary':'outline'} disabled={busy||model.id===selected} onClick={()=>onSelect(model.id)}>{model.id===selected?'Research selected':'Use for research'}</Button><Button size="sm" variant={model.id===selectedEditorial?'secondary':'outline'} disabled={busy||model.id===selectedEditorial} onClick={()=>onEditorial(model.id)}>{model.id===selectedEditorial?'Editorial selected':'Use for editing'}</Button></TableCell></TableRow>)}{!rows.length&&<TableRow><TableCell colSpan={6} className="text-muted-foreground py-6 text-center">{models.length?'No matching models':'Loading models…'}</TableCell></TableRow>}</TableBody></Table>
    {rows.length>100&&<p className="text-xs text-muted-foreground">Showing 100 of {rows.length} models. Search to narrow the results.</p>}
  </CardContent></Card>
}

async function api(path, options = {}) {
  const headers = { 'Content-Type': 'application/json' }
  const token = needsAuth && sessionStorage.getItem('voxloom-token')
  if (token) headers.Authorization = 'Bearer ' + token
  const response = await fetch('/api/v1' + path, { ...options, headers })
  if (!response.ok) {
    const body = await response.json().catch(() => ({}))
    throw new Error(body.error?.message || `HTTP ${response.status}`)
  }
  return response.headers.get('content-type')?.includes('json') ? response.json() : response.text()
}

async function allPages(path) {
  const items = []
  for (let offset = 0; ; offset += 500) {
    const page = await api(path + '?limit=500&offset=' + offset)
    items.push(...page)
    if (page.length < 500) return items
  }
}

function Link({ href, children }) {
  if (!href) return null
  return <Button asChild size="sm" variant="link" className="h-auto min-h-8 gap-1 px-1 py-1 text-xs font-medium whitespace-normal text-left">
    <a href={href} target="_blank" rel="noopener noreferrer">{children}<ExternalLink aria-hidden="true" className="size-3" /></a>
  </Button>
}

function Status({ state }) {
  const color = ['completed','imported','ready'].includes(state) ? 'bg-success-muted text-success' :
    state === 'failed' ? 'bg-danger-muted text-destructive' :
    running.includes(state) || ['running','uploading','verifying'].includes(state) ? 'bg-info-muted text-primary' : 'bg-muted text-muted-foreground'
  return <Badge variant="secondary" className={color}><span aria-hidden="true" className="size-1.5 rounded-full bg-current" />{state.replaceAll('_', ' ')}</Badge>
}

function waitingForSource(job) {
  return job.state === 'queued' && job.not_before && /^Waiting for (primary web source|a fresh primary web render|rendered primary source|the refreshed primary EPUB)/.test(job.failure?.message || '')
}

function JobStatus({job}) {
  return <Status state={waitingForSource(job) ? 'waiting_for_source' : job.state}/>
}

function JobIssue({job}) {
  if (!job.failure) return null
  return <p className={`mt-1 break-words text-xs ${waitingForSource(job) ? 'text-muted-foreground' : 'text-destructive'}`}>{job.failure.message}{waitingForSource(job)&&<span className="block mt-1">Next source check {new Date(job.not_before).toLocaleString()} · no generation attempt used</span>}</p>
}

function EvidenceReview({detail}) {
  const result = detail.output?.response ?? detail.output
  if (!result || !Array.isArray(result.evidence)) return null
  return <div className="mt-3 rounded-md border p-3 space-y-2 text-sm"><p className="font-medium">{result.passed === false ? 'Material issues need repair' : 'Evidence review'}</p><div className="flex flex-wrap gap-2"><Badge variant="secondary">{result.evidence.length} evidence references</Badge>{Array.isArray(result.issues)&&<Badge variant="secondary">{result.issues.length} material issues</Badge>}{Array.isArray(result.advisory)&&<Badge variant="secondary">{result.advisory.length} editorial suggestions</Badge>}</div>{result.checkpoint_restored&&<p className="text-xs text-muted-foreground">Restored from approved checkpoint</p>}</div>
}

function AudiobookVerification({detail}) {
  const result = detail.output
  if (!result?.source_to_narration || !result?.narration_to_audio) return null
  const source = result.source_to_narration
  const speech = result.narration_to_audio
  return <div className="mt-3 rounded-md border p-3 space-y-2 text-sm"><p className="font-medium">{result.passed ? 'Chapter verified' : 'Chapter needs repair'}</p><dl className="grid grid-cols-2 gap-2 tabular-nums"><dt>Source words</dt><dd>{source.expected_words.toLocaleString()}</dd><dt>Narration words</dt><dd>{source.actual_words.toLocaleString()}</dd><dt>Recognised audio words</dt><dd>{speech.actual_words.toLocaleString()}</dd><dt>Source coverage</dt><dd>{(source.coverage*100).toFixed(1)}%</dd><dt>Speech coverage</dt><dd>{(speech.coverage*100).toFixed(1)}%</dd><dt>Duration</dt><dd>{(result.duration_seconds/60).toFixed(2)} min</dd><dt>Words per minute</dt><dd>{result.words_per_minute}</dd></dl>{result.duration_warning&&<p className="text-muted-foreground">Unusual narration speed</p>}</div>
}

function FishProgress({job}) {
  const progress = job.speech_progress
  const audiobookPercent = job.kind==='audiobook' ? job.generation_progress?.match(/^\s*(\d+(?:\.\d+)?)%/) : null
  const percent = progress?.percent ?? (audiobookPercent ? Number(audiobookPercent[1]) : job.state==='completed'&&['audiobook','podcast','podcast_series'].includes(job.kind)?100:null)
  if (percent==null) return null
  return <div className="mt-3 space-y-1.5"><div className="flex justify-between gap-2 text-xs"><span className="font-medium">Fish speech{progress?` · ${progress.phase}`:''}</span><span className="tabular-nums">{percent.toFixed(1)}%</span></div><progress aria-label="Fish speech generation progress" className="h-2 w-full accent-primary" value={percent} max={100}/>{progress&&<p className="text-xs text-muted-foreground">{progress.completed} of {progress.total} batches completed</p>}</div>
}

function PipelineInspector({ book, onClose }) {
  const [pipeline, setPipeline] = useState(null)
  const [selected, setSelected] = useState(null)
  const [detail, setDetail] = useState(null)
  const [error, setError] = useState('')
  const [copyMessage, setCopyMessage] = useState('')
  async function copy(content) {
    try { await navigator.clipboard.writeText(content); setCopyMessage('Copied to clipboard') }
    catch { setCopyMessage('Unable to copy. Select the text to copy it manually.') }
  }
  useEffect(() => {
    let active = true
    async function refresh() {
      try { const value = await api(`/books/${book.id}/pipeline`); if (active) { setPipeline(value); setError('') } }
      catch(e) { if (active) setError(e.message) }
    }
    refresh()
    const timer = setInterval(refresh, 5000)
    return () => { active = false; clearInterval(timer) }
  }, [book.id])
  useEffect(() => {
    if (!selected) return
    let active = true
    setDetail(null)
    async function refresh() {
      try { const value = await api(selected.paste?`/content/pastes/${selected.paste}/pipeline/${selected.step}`:`/jobs/${selected.job}/pipeline/${selected.step}`); if (active) setDetail(value) }
      catch(e) { if (active) setError(e.message) }
    }
    refresh()
    const timer = setInterval(refresh, 5000)
    return () => { active = false; clearInterval(timer) }
  }, [selected])
  const sections = ['prompt', 'input', 'output', 'error']
  return <Dialog open onOpenChange={open => { if (!open) onClose() }}><DialogContent className="max-w-6xl p-0" id="pipeline-inspector"><div className="flex items-start justify-between gap-3 border-b px-6 py-5"><div><DialogTitle className="text-xl font-semibold tracking-tight">{book.title}</DialogTitle><DialogDescription className="mt-1 text-sm text-muted-foreground">Pipeline · Live execution history</DialogDescription></div><Button variant="ghost" size="icon" aria-label="Close pipeline" onClick={onClose}><X /></Button></div>
    <CardContent className="space-y-4 py-4">
      {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
      <div className="grid gap-4 lg:grid-cols-[minmax(260px,1fr)_minmax(0,2fr)]">
        <div className="space-y-3 max-h-[35dvh] overflow-y-auto pr-2 lg:max-h-[65dvh]">
          {!pipeline && <p className="text-sm text-muted-foreground">Loading pipeline…</p>}
          {pipeline?.input&&<div className="rounded-lg border p-3"><div className="flex justify-between gap-2"><span className="font-medium">Content import</span><Status state="completed"/></div><p className="text-xs text-muted-foreground mt-1">{pipeline.input.linkding_url?'Firefox · Linkding':pipeline.paste?'Pasted text · EPUB':'BookOrbit'} </p><div className="flex flex-wrap gap-1 mt-2"><Link href={pipeline.input.bookorbit_url}>BookOrbit</Link><Link href={pipeline.input.linkding_url}>Bookmark</Link><Link href={pipeline.input.notebook_url}>Notebook</Link><Link href={pipeline.input.notebook_source_url}>Source</Link></div></div>}
          {pipeline?.paste&&<div className="rounded-lg border p-3"><h3 className="font-medium">Text intake</h3><Button variant="outline" size="sm" className="mt-2" onClick={()=>setSelected({paste:pipeline.paste.item.id,step:'original'})}>Original pasted text</Button>{pipeline.paste.steps.map(step=><button key={step.id} type="button" onClick={()=>setSelected({paste:pipeline.paste.item.id,step:step.id})} className="mt-2 w-full rounded-md border px-3 py-2 text-left hover:bg-muted"><div className="flex items-center justify-between gap-1"><span className="text-sm">{step.stage}</span><Status state={step.status}/></div></button>)}</div>}
          {pipeline?.jobs.map(({job,steps}) => <div key={job.id} className="rounded-lg border p-3"><div className="flex items-center justify-between gap-2"><span className="font-medium capitalize">{job.kind.replaceAll('_',' ')}</span><JobStatus job={job}/></div>{job.generation_progress&&<p className="text-xs text-muted-foreground mt-1">{job.generation_progress}</p>}<FishProgress job={job}/><JobIssue job={job}/>
            {!steps.length&&<p className="text-xs text-muted-foreground mt-3">No recorded steps for this job yet.</p>}
            {steps.map(step=><button key={step.id} type="button" onClick={()=>setSelected({job:job.id,step:step.id})} className={`mt-2 w-full rounded-md border px-3 py-2 text-left hover:bg-muted ${selected?.step===step.id?'bg-muted border-primary':''}`}><div className="flex flex-wrap items-center justify-between gap-1"><span className="text-sm font-medium">{step.stage}</span><Status state={step.status}/></div><p className="text-xs text-muted-foreground mt-1">{step.model || 'Workflow'} · {step.started_at ? new Date(step.started_at).toLocaleTimeString() : ''}</p></button>)}
          </div>)}
          {pipeline?.jobs.length===0&&<p className="text-sm text-muted-foreground">Waiting for generation jobs.</p>}
        </div>
        <div className="rounded-lg border p-4 min-w-0 max-h-[65dvh] overflow-y-auto">
          <p className="text-sm text-muted-foreground" role="status">{copyMessage}</p>
          {!detail ? <p className="text-sm text-muted-foreground">{selected?'Loading step…':'Select a step to inspect its model, prompt, input and output.'}</p> : <><div className="flex flex-wrap items-center justify-between gap-2"><h3 className="font-semibold">{detail.stage}</h3><Status state={detail.status}/></div><p className="text-sm text-muted-foreground mt-2">{detail.model || 'Workflow'} · {detail.started_at && new Date(detail.started_at).toLocaleString()}</p>{detail.finished_at&&detail.started_at&&<p className="text-xs text-muted-foreground">Duration {Math.max(0,Math.round((new Date(detail.finished_at)-new Date(detail.started_at))/1000))}s</p>}
          <EvidenceReview detail={detail}/><AudiobookVerification detail={detail}/>{sections.filter(key=>detail[key]!=null).map(key=>{const content=typeof detail[key]==='string'?detail[key]:JSON.stringify(detail[key],null,2);return <div key={key} className="mt-4"><div className="flex items-center justify-between"><h4 className="text-sm font-medium capitalize">{key}</h4><Button size="sm" variant="ghost" aria-label={`Copy ${key}`} onClick={()=>copy(content)}>Copy</Button></div><pre className="mt-1 rounded-md bg-muted p-3 text-sm whitespace-pre-wrap wrap-anywhere font-mono select-text">{content}</pre></div>})}</>}
        </div>
      </div>
    </CardContent></DialogContent></Dialog>
}

function App() {
  const [data, setData] = useState({ books: [], jobs: [], media: [], providers: [], reset: null, imports: { enabled: false, entries: [] }, pastes:{enabled:false,entries:[]} })
  const [pasteText,setPasteText] = useState('')
  const [pasteTitle,setPasteTitle] = useState('')
  const [pasteAuthor,setPasteAuthor] = useState('')
  const [pasteOutputs,setPasteOutputs] = useState('both')
  const [pasteBusy,setPasteBusy] = useState(false)
  const [pasteMessage,setPasteMessage] = useState('')
  const [pasteError,setPasteError] = useState('')
  const [inspect,setInspect] = useState(null)
  const inspectionTrigger = useRef(null)
  function openInspection(book) {
    inspectionTrigger.current = document.activeElement
    setInspect(book)
  }
  function closeInspection() {
    setInspect(null)
    requestAnimationFrame(()=>inspectionTrigger.current?.focus())
  }
  const [page, setPage] = useState('overview')
  const [importFilter, setImportFilter] = useState('all')
  const [importBusy, setImportBusy] = useState(null)
  const [search, setSearch] = useState('')
  const [filter, setFilter] = useState('')
  const [kind, setKind] = useState('')
  const [error, setError] = useState('')
  const [updated, setUpdated] = useState(null)
  const [busy, setBusy] = useState(false)
  const [token, setToken] = useState('')
  const [bookmarkUrl, setBookmarkUrl] = useState('')
  const [bookmarkTags, setBookmarkTags] = useState('')
  const [bookmarkMode, setBookmarkMode] = useState('')
  const [pasteMode, setPasteMode] = useState('')
  const [bookmarkModel, setBookmarkModel] = useState('')
  const [pasteModel, setPasteModel] = useState('')
  const [bookmarkEditorial, setBookmarkEditorial] = useState('')
  const [pasteEditorial, setPasteEditorial] = useState('')
  const [bookmarkProduction,setBookmarkProduction]=useState({})
  const [pasteProduction,setPasteProduction]=useState({})
  const [bookmarkResult, setBookmarkResult] = useState(null)
  const [bookmarkError, setBookmarkError] = useState('')
  const [savingBookmark, setSavingBookmark] = useState(false)
  const [confirmReset, setConfirmReset] = useState(false)
  const [resetMode, setResetMode] = useState('local')
  const [pendingMode, setPendingMode] = useState(null)
  const [turboEstimate, setTurboEstimate] = useState(null)
  const [estimateError, setEstimateError] = useState('')
  const [turboModels, setTurboModels] = useState([])
  const [modelError, setModelError] = useState('')
  const [resetConfirmation, setResetConfirmation] = useState('')
  const loadSequence = useRef(0)
  const appliedSequence = useRef(0)
  const resetting = ['running', 'failed'].includes(data.reset?.state)
  const requiredConfirmation = resetMode==='turbo'?'RESET TURBO':resetMode==='hybrid'?'RESET HYBRID':'RESET'
  const retryReset = data.reset?.state === 'failed'
  const defaultMode = data.reset?.mode || 'local'
  const selectedModel = data.reset?.turbo_model_name || 'minimax/minimax-m4'
  const selectedEditorial = data.reset?.editorial_model_name || 'qwen/qwen4-max'
  async function calculateTurbo() {
    setEstimateError(''); setTurboEstimate(null)
    try { setTurboEstimate(await api('/library/turbo/estimate?calculate=true')) }
    catch(e) { setEstimateError(e.message) }
  }
  useEffect(() => {
    if (!['settings','add'].includes(page)||!data.reset?.turbo_enabled) return
    let active = true
    api('/library/turbo/estimate').then(value=>{if(active)setTurboEstimate(value)}).catch(e=>{if(active)setEstimateError(e.message)})
    return ()=>{active=false}
  },[page,data.reset?.turbo_enabled])
  useEffect(() => {
    if (!['settings','add'].includes(page)||!data.reset?.turbo_enabled) return
    let active=true
    api('/library/turbo/models').then(value=>{if(active){setTurboModels(value.models);setModelError('')}}).catch(e=>{if(active)setModelError(e.message)})
    return ()=>{active=false}
  },[page,data.reset?.turbo_enabled,turboEstimate?.state])
  useEffect(() => {
    if (turboEstimate?.state !== 'running') return
    let active = true
    const timer = setInterval(async()=>{
      try { const estimate = await api('/library/turbo/estimate'); if(active) setTurboEstimate(estimate) }
      catch(e) { if(active) setEstimateError(e.message) }
    }, 2000)
    return ()=>{active=false;clearInterval(timer)}
  }, [turboEstimate?.state])
  async function configureTurbo(model,mode=null,editorial_model=null,production=null) {
    setBusy(true);setModelError('')
    try {const reset=await api('/library/turbo/settings',{method:'POST',body:JSON.stringify({model,mode,editorial_model,production})});setData(previous=>({...previous,reset}));if(mode)setPendingMode(null);if((model||editorial_model||production)&&turboEstimate?.state==='completed')await calculateTurbo()}
    catch(e){setModelError(e.message)}finally{setBusy(false)}
  }
  async function openReset(mode) {
    setResetMode(mode); setResetConfirmation(''); setConfirmReset(true)
    if (mode!=='local' && !retryReset) {
      try {
        const estimate = turboEstimate || await api('/library/turbo/estimate')
        setTurboEstimate(estimate)
        if (estimate.state!=='running' && (estimate.state!=='completed'||estimate.model!==selectedModel||estimate.budget_version<2||estimate.editorial_model!==selectedEditorial)) await calculateTurbo()
      } catch(e) {setEstimateError(e.message)}
    }
  }
  async function resetLibrary(event) {
    event.preventDefault()
    setBusy(true)
    try {
      const reset = await api('/library/reset', { method: 'POST', body: JSON.stringify({ confirmation: resetConfirmation, mode:resetMode }) })
      appliedSequence.current = ++loadSequence.current
      setData(previous=>currentRun({...previous,reset}))
      setInspect(null)
      setError('')
      setConfirmReset(false)
      setResetConfirmation('')
      await load()
    } catch (e) { setError(e.message) }
    finally { setBusy(false) }
  }
  async function saveBookmark(event) {
    event.preventDefault()
    setBookmarkError('')
    setBookmarkResult(null)
    setSavingBookmark(true)
    try {
      const result = await api('/linkding/bookmarks', {
        method: 'POST',
        body: JSON.stringify({ url: bookmarkUrl.trim(), tags: bookmarkTags.split(',').map(tag => tag.trim()).filter(Boolean), mode:bookmarkMode||((bookmarkModel||bookmarkEditorial)?defaultMode:null), model:(bookmarkMode||defaultMode)==='local'?null:bookmarkModel||null, editorial_model:(bookmarkMode||defaultMode)==='local'?null:bookmarkEditorial||null, production:Object.keys(bookmarkProduction).length?bookmarkProduction:null })
      })
      setBookmarkResult(result)
      setBookmarkUrl('')
      setBookmarkTags('')
      setBookmarkMode(''); setBookmarkModel(''); setBookmarkEditorial(''); setBookmarkProduction({})
    } catch (e) {
      setBookmarkError(e.message)
    } finally {
      setSavingBookmark(false)
    }
  }
  const load = useCallback(async () => {
    const sequence = ++loadSequence.current
    try {
      const [books, jobs, media, providers, reset, imports, pastes] = await Promise.all([
        allPages('/books'), allPages('/jobs'), api('/media'), api('/providers?check=true'), api('/library/reset'), api('/linkding/imports'),api('/content/pastes')
      ])
      if (sequence < appliedSequence.current) return
      appliedSequence.current = sequence
      setData(currentRun({ books, jobs, media, providers, reset, imports, pastes }))
      if (['running','failed'].includes(reset.state)) setInspect(null)
      setUpdated(new Date())
      setError('')
    } catch (e) { if(sequence>=appliedSequence.current) setError(e.message) }
  }, [])
  async function savePaste(event) {
    event.preventDefault(); setPasteError(''); setPasteMessage(''); setPasteBusy(true)
    try {
      const item=await api('/content/pastes',{method:'POST',body:JSON.stringify({text:pasteText,title:pasteTitle||null,author:pasteAuthor||null,outputs:pasteOutputs,mode:pasteMode||((pasteModel||pasteEditorial)?defaultMode:null),model:(pasteMode||defaultMode)==='local'?null:pasteModel||null,editorial_model:(pasteMode||defaultMode)==='local'?null:pasteEditorial||null,production:Object.keys(pasteProduction).length?pasteProduction:null})})
      setPasteMessage(`${item.title} · ${item.state}`); setPasteText(''); setPasteTitle(''); setPasteAuthor(''); setPasteMode(''); setPasteModel(''); setPasteEditorial(''); setPasteProduction({}); await load()
    } catch(e) {setPasteError(e.message)} finally {setPasteBusy(false)}
  }
  useEffect(() => {
    load()
    const timer = setInterval(load, 15000)
    return () => clearInterval(timer)
  }, [load])
  async function mutate(path) {
    setBusy(true)
    try { await api(path, { method: 'POST' }); await load() }
    catch (e) { setError(e.message) }
    finally { setBusy(false) }
  }
  async function retryImport(id, action) {
    setImportBusy(id)
    try { await api(`/linkding/imports/${id}/retry`, { method:'POST', body:JSON.stringify({ action }) }); await load() }
    catch (e) { setError(e.message) }
    finally { setImportBusy(null) }
  }
  const imports = [...data.imports.entries.map(item => ({...item, input:'Linkding'})), ...data.books.filter(book => !book.linkding_url).map(book => ({
    id:book.id, book_id:book.id, input:data.pastes.entries.some(p=>p.book_id===book.id)?'Pasted text':'BookOrbit', title:book.title, render_state:'source', import_state:'imported', bookorbit_url:book.bookorbit_url, notebook_url:book.notebook_url, source_url:book.notebook_source_url,
    research_sources:book.research_source_count, jobs:data.jobs.filter(job => job.book_id === book.id), media:data.media.filter(item => item.book_id === book.id), tags:[]
  }))]
  const needsAttention = item => item.render_state === 'failed' || item.import_state === 'failed' || item.jobs.some(job => job.state === 'failed')
  const importRows = imports.filter(item => importFilter === 'all' || (importFilter === 'attention' && needsAttention(item)) || (importFilter === 'pending' && !needsAttention(item) && item.import_state !== 'removed' && (!item.source_url || item.jobs.some(job => ['queued',...running].includes(job.state)))) || (importFilter === 'linkding' && item.input === 'Linkding') || (importFilter === 'bookorbit' && item.input === 'BookOrbit') || (importFilter === 'paste' && item.input === 'Pasted text'))
  const books = useMemo(() => new Map(data.books.map(book => [book.id, book])), [data.books])
  const jobs = data.jobs.filter(job => {
    const book = books.get(job.book_id)
    return (!filter || job.state === filter) && (!kind || job.kind === kind) &&
      (!search || [book?.title, ...(book?.authors || []), job.book_id].join(' ').toLowerCase().includes(search.toLowerCase()))
  })
  const stats = [
    { label: 'Content', value: data.books.length, icon: BookOpen },
    { label: 'Queued', value: data.jobs.filter(j => ['discovered', 'queued'].includes(j.state)).length, icon: Clock3 },
    { label: 'Processing', value: data.jobs.filter(j => running.includes(j.state)).length, icon: Activity },
    { label: 'Completed', value: data.jobs.filter(j => j.state === 'completed').length, icon: CircleCheck },
    { label: 'Failed', value: data.jobs.filter(j => j.state === 'failed').length, icon: CircleAlert }
  ]
  const navigation = [
    { id: 'overview', label: 'Overview', icon: LayoutDashboard },
    { id: 'content', label: 'Content', icon: BookOpen },
    { id: 'jobs', label: 'Generation', icon: ListMusic },
    { id: 'add', label: 'Add content', icon: Plus },
    { id: 'settings', label: 'Settings', icon: Settings },
  ]
  function navigate(next) {
    setPage(next)
    window.scrollTo({ top: 0, behavior: 'instant' })
  }
  const activeJobs = data.jobs.filter(job => running.includes(job.state))
  return <div className="min-h-screen">
    <a href="#main-content" className="sr-only focus:not-sr-only focus:fixed focus:z-50 focus:rounded-lg focus:bg-card focus:p-3">Skip to content</a>
    <aside className="app-sidebar border-b md:fixed md:inset-y-0 md:left-0 md:z-30 md:w-60 md:border-r md:border-b-0">
      <div className="flex flex-col gap-5 px-4 py-5 md:px-5 md:py-7">
        <div className="flex items-center gap-3">
          <div className="rounded-lg bg-primary p-2 text-primary-foreground"><AudioLines aria-hidden="true" className="size-5" /></div>
          <span className="text-xl font-semibold tracking-tight">Voxloom</span>
        </div>
        <nav aria-label="Main navigation" className="grid grid-cols-5 gap-1 md:flex md:flex-col">
          {navigation.map(({id,label,icon:Icon}) => <Button key={id} variant={page===id?'secondary':'ghost'} aria-current={page===id?'page':undefined} className={`h-auto min-h-14 flex-col gap-1 whitespace-normal px-1 py-2 text-center text-[11px] md:h-11 md:min-h-0 md:flex-row md:justify-start md:gap-3 md:whitespace-nowrap md:px-3 md:text-sm ${page===id?'text-primary':''}`} onClick={()=>navigate(id)}><Icon aria-hidden="true" />{label}</Button>)}
        </nav>
      </div>
    </aside>
    <div className="md:pl-60">
    <header className="app-toolbar sticky top-0 z-20 border-b bg-card">
      <div className="mx-auto flex max-w-[1500px] flex-wrap items-center justify-between gap-3 px-4 py-3 sm:px-7 lg:px-10">
        <p className="text-xs text-muted-foreground" role="status">{updated ? `Updated ${updated.toLocaleTimeString()}` : 'Connecting…'}</p>
        <div className="flex flex-wrap items-center gap-2">
          {needsAuth && <><Input aria-label="API token" type="password" placeholder="API token" value={token} onChange={e => setToken(e.target.value)} className="w-44" /><Button variant="outline" onClick={() => {sessionStorage.setItem('voxloom-token', token); setToken(''); load()}}>Use token</Button></>}
          <Button variant="outline" onClick={load}><RefreshCw className="size-4" />Refresh</Button>
          <Button disabled={busy || resetting} onClick={() => mutate('/books/sync')}>Sync library</Button>
        </div>
      </div>
    </header>
    <main id="main-content" className="mx-auto max-w-[1500px] space-y-6 px-4 py-7 sm:px-7 lg:px-10">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="text-3xl font-semibold tracking-tight sm:text-4xl">{navigation.find(item=>item.id===page).label}</h1>
        {page==='overview' && <Button onClick={()=>navigate('add')}><Plus />Add content</Button>}
      </div>
      {error && <div role="alert" className="rounded-lg border border-destructive/30 bg-danger-muted p-4 text-sm text-destructive">{error} <Button variant="link" onClick={load}>Retry</Button></div>}
      {data.reset?.message && <div role="status" className="rounded-lg border bg-card p-4 text-sm">{data.reset.message}</div>}
      {page==='add' && linkdingEnabled && <Card className="gap-4 py-5">
        <CardHeader className="px-5"><CardTitle>Add a link to Linkding</CardTitle></CardHeader>
        <CardContent className="px-5">
          <form onSubmit={saveBookmark} className="flex flex-col gap-3 lg:flex-row lg:items-end">
            <label className="flex-1 space-y-1.5 text-sm font-medium">URL<Input className="mt-1.5" type="url" required placeholder="https://…" value={bookmarkUrl} onChange={event => setBookmarkUrl(event.target.value)} /></label>
            <label className="w-full space-y-1.5 text-sm font-medium lg:max-w-72">Tags<Input className="mt-1.5" placeholder="research, reading" value={bookmarkTags} onChange={event => setBookmarkTags(event.target.value)} /></label>
            <Button disabled={resetting || savingBookmark || !bookmarkUrl.trim()} type="submit">{savingBookmark ? 'Saving…' : 'Add bookmark'}</Button>
          </form>
          {data.reset?.turbo_enabled&&<IntakeMode mode={bookmarkMode} setMode={setBookmarkMode} model={bookmarkModel} setModel={setBookmarkModel} editorial={bookmarkEditorial} setEditorial={setBookmarkEditorial} defaultEditorial={selectedEditorial} defaultMode={defaultMode} defaultModel={selectedModel} models={turboModels} estimate={turboEstimate}/>}
          <ProductionOptions value={bookmarkProduction} onChange={setBookmarkProduction} defaults={data.reset?.production} inherited/>
          {bookmarkError && <p className="mt-3 text-sm text-destructive" role="alert">{bookmarkError}</p>}
          {bookmarkResult && <div className="mt-3 flex flex-wrap items-center gap-2 text-sm" role="status"><CircleCheck className="size-4 text-success" />Saved {bookmarkResult.title || 'bookmark'} to Linkding.<Link href={bookmarkResult.linkding_url}>Open bookmark</Link></div>}
        </CardContent>
      </Card>}
      {page==='add' && data.pastes.enabled && <Card className="gap-4 py-5"><CardHeader className="px-5"><CardTitle>Paste text</CardTitle></CardHeader><CardContent className="px-5">
        <form onSubmit={savePaste} className="space-y-3">
          <div className="grid gap-3 md:grid-cols-2"><label className="space-y-1 text-sm">Title (optional)<Input placeholder="Suggested from your text" value={pasteTitle} onChange={e=>setPasteTitle(e.target.value)} /></label><label className="space-y-1 text-sm">Author (optional)<Input value={pasteAuthor} onChange={e=>setPasteAuthor(e.target.value)} /></label></div>
          <label className="block space-y-1 text-sm">Content<textarea required rows={7} value={pasteText} onChange={e=>setPasteText(e.target.value)} placeholder="Paste an article, notes or other text…" className="w-full rounded-md border bg-background p-3 text-sm resize-y focus-visible:ring-2 focus-visible:ring-ring" /></label>
          {data.reset?.turbo_enabled&&<IntakeMode mode={pasteMode} setMode={setPasteMode} model={pasteModel} setModel={setPasteModel} editorial={pasteEditorial} setEditorial={setPasteEditorial} defaultEditorial={selectedEditorial} defaultMode={defaultMode} defaultModel={selectedModel} models={turboModels} estimate={turboEstimate} text={pasteText} outputs={pasteOutputs} title={pasteTitle}/>}
          <ProductionOptions value={pasteProduction} onChange={setPasteProduction} defaults={data.reset?.production} inherited/>
          <div className="flex flex-wrap items-end gap-3"><label className="space-y-1 text-sm">Output<select className="block h-9 rounded-md border bg-card px-3 text-sm" value={pasteOutputs} onChange={e=>setPasteOutputs(e.target.value)}><option value="both">Research, podcast and read-aloud</option><option value="podcast">Research and podcast</option><option value="audiobook">Research and read-aloud</option><option value="research">Research only</option></select></label><Button type="submit" disabled={resetting||pasteBusy||!pasteText.trim()}>{pasteBusy?'Saving…':'Add content'}</Button></div>
          <p className="text-xs text-muted-foreground">Creates a BookOrbit EPUB. The selected research model derives public search queries from your content.</p>
          {pasteError&&<p role="alert" className="text-sm text-destructive">{pasteError}</p>}{pasteMessage&&<p role="status" className="text-sm">{pasteMessage}</p>}
        </form>
        {data.pastes.entries.filter(p=>!p.book_id||p.state!=='imported').map(p=><div key={p.id} className="mt-3 rounded-md border p-3 flex flex-wrap gap-2 items-center"><span className="text-sm font-medium">{p.title}</span><Status state={p.state}/>{p.error&&<span className="text-xs text-destructive">{p.error}</span>}{['failed','uploading','verifying'].includes(p.state)&&<Button size="sm" variant="outline" disabled={resetting} onClick={()=>mutate(`/content/pastes/${p.id}/retry`)}>Retry import</Button>}</div>)}
      </CardContent></Card>}
      {inspect&&<PipelineInspector key={inspect.id} book={inspect} onClose={closeInspection}/>}
      {page==='settings' && data.reset?.enabled && <Card className="gap-4"><CardHeader><CardTitle>Library maintenance</CardTitle></CardHeader><CardContent className="space-y-4">{data.reset.turbo_enabled?<><p className="text-sm text-muted-foreground">Active mode: <strong>{modeLabel(defaultMode)}</strong></p><ModeSelect value={pendingMode||defaultMode} onChange={setPendingMode} disabled={busy||resetting} label="Default generation mode"/><div className="flex flex-wrap items-center gap-3"><Button disabled={busy||resetting||!pendingMode||pendingMode===defaultMode} onClick={()=>configureTurbo(null,pendingMode)}>Apply to queued and future jobs</Button><p className="text-sm text-muted-foreground">Full library estimate {turboEstimate?.state==='completed'?costRange(modeRange(turboEstimate,pendingMode||defaultMode)):(pendingMode||defaultMode)==='local'?'$0.00':'—'}</p></div><p className="text-sm text-muted-foreground">Switching applies to jobs that have not started. Running jobs retain their assigned mode.</p></>:<p className="text-sm">All local generation</p>}<div className="flex flex-wrap gap-3">{(data.reset.turbo_enabled?generationModes:generationModes.slice(0,1)).map(mode=><Button key={mode.value} variant={mode.value==='local'?'destructive':'outline'} disabled={busy||data.reset.state==='running'||(retryReset&&defaultMode!==mode.value)} onClick={()=>openReset(mode.value)}>{retryReset&&defaultMode===mode.value?`Retry ${mode.label} reset`:`Reset & regenerate · ${mode.label}`}</Button>)}</div></CardContent></Card>}
      {page==='settings'&&data.reset?.enabled&&<ProductionSettings key={JSON.stringify(data.reset.production)} defaults={data.reset.production} busy={busy||resetting} onSave={production=>configureTurbo(null,null,null,production)}/>}
      {page==='settings'&&data.reset?.turbo_enabled&&<TurboModels models={turboModels} selected={selectedModel} selectedEditorial={selectedEditorial} onEditorial={model=>configureTurbo(null,null,model)} estimate={turboEstimate} busy={busy||resetting} error={modelError||estimateError} onSelect={configureTurbo} onEstimate={calculateTurbo}/>}
      <Dialog open={confirmReset} onOpenChange={open=>{setConfirmReset(open);if(!open)setResetConfirmation('')}}><DialogContent><DialogTitle className="mb-3 text-xl font-semibold">Reset & regenerate · {modeLabel(resetMode)}</DialogTitle>
        <DialogDescription asChild>
        <p className="mb-4 text-sm text-muted-foreground">Stop generation, remove Voxloom-generated audio, Notebook sources and research notes, and queue the entire library again. Original ebooks, bookmarks and manual Notebook content are preserved.</p>
        </DialogDescription>
        {data.reset?.turbo_enabled&&!retryReset&&<ModeSelect value={resetMode} onChange={mode=>{setResetConfirmation('');openReset(mode)}} label="Regeneration mode"/>}
        <div className="mb-4 space-y-3 rounded-lg border bg-muted p-4"><h3 className="font-semibold">Estimated OpenRouter cost</h3><p className="text-sm text-muted-foreground">{generationModes.find(mode=>mode.value===resetMode)?.description} Embeddings and quality checks remain local.</p>{resetMode==='local'?<p className="text-2xl font-semibold tabular-nums">$0.00</p>:retryReset?<p className="text-sm">Resume the previously confirmed reset.</p>:turboEstimate?.state==='completed'?<><p className="text-2xl font-semibold tabular-nums">{costRange(modeRange(turboEstimate,resetMode))}</p><p className="text-sm">Language model {costRange([turboEstimate.language_low_usd,turboEstimate.language_high_usd])} · Fish speech {resetMode==='hybrid'?'$0.00':costRange([turboEstimate.audiobook_usd+turboEstimate.podcast_low_usd,turboEstimate.audiobook_usd+turboEstimate.podcast_high_usd])}</p><p className="text-xs text-muted-foreground">{turboEstimate.measured} of {turboEstimate.books} sources measured · {turboEstimate.podcasts} podcasts. Based on cleaned text, expected transcript lengths and current API prices. Actual charges vary with reasoning, speech length, cache hits and retries.</p><p className="text-xs text-muted-foreground">{selectedModel}: {dollar(turboEstimate.input_per_million_tokens)} input and {dollar(turboEstimate.output_per_million_tokens)} output / million tokens.</p>{turboEstimate.missing>0&&<p className="text-sm text-destructive">{turboEstimate.missing} sources could not be measured.</p>}<Button variant="outline" size="sm" onClick={calculateTurbo}>Recalculate</Button></>:turboEstimate?.state==='failed'||estimateError?<><p role="alert" className="text-sm text-destructive">{estimateError||turboEstimate?.message}</p><Button variant="outline" onClick={calculateTurbo}>Retry estimate</Button></>:<p role="status" className="text-sm">{turboEstimate?.message||'Measuring library text…'} {turboEstimate?.books?`${turboEstimate.measured+turboEstimate.missing} / ${turboEstimate.books}`:''}</p>}</div>
        <form onSubmit={resetLibrary} className="flex flex-wrap items-end gap-3"><label className="space-y-1 text-sm">Type {requiredConfirmation} to confirm<Input value={resetConfirmation} onChange={e => setResetConfirmation(e.target.value)} autoFocus /></label><Button type="submit" variant="destructive" disabled={busy || resetConfirmation !== requiredConfirmation || (resetMode!=='local'&&!retryReset&&(turboEstimate?.state!=='completed'||turboEstimate.model!==selectedModel||turboEstimate.budget_version<2||turboEstimate.editorial_model!==selectedEditorial))}>{resetMode==='local'?'Reset library':'Start paid regeneration'}</Button><Button type="button" variant="outline" onClick={() => {setConfirmReset(false); setResetConfirmation('')}}>Cancel</Button></form>
      </DialogContent></Dialog>
      {page==='overview' && <><div className="grid grid-cols-2 gap-3 xl:grid-cols-5">
        {stats.map(({label, value, icon: Icon}) => <Card key={label} className="gap-2 py-4"><CardHeader className="flex flex-row items-center justify-between px-5"><CardTitle className="text-sm font-medium text-muted-foreground">{label}</CardTitle><Icon aria-hidden="true" className="size-4 text-muted-foreground" /></CardHeader><CardContent className="px-5"><p className="text-3xl font-semibold tabular-nums">{updated?value:'—'}</p></CardContent></Card>)}
      </div>
      <Card className="gap-4 py-5"><CardHeader className="flex flex-row items-center justify-between gap-2"><CardTitle className="text-lg">Now processing</CardTitle><Button variant="link" onClick={()=>navigate('jobs')}>All jobs<ArrowRight /></Button></CardHeader><CardContent className="divide-y">
        {activeJobs.map(job=><div key={job.id} className="flex flex-wrap items-center justify-between gap-3 py-3 first:pt-0 last:pb-0"><div className="min-w-0 flex-1"><h2 className="font-medium leading-snug">{books.get(job.book_id)?.title || job.book_id}</h2><p className="mt-1 text-sm text-muted-foreground capitalize">{job.kind.replaceAll('_',' ')}{job.generation_mode?` · ${modeLabel(job.generation_mode)}`:''}{job.generation_device?` · ${job.generation_device}`:''}</p>{job.generation_progress&&<p className="mt-2 break-words text-sm">{job.generation_progress}</p>}</div><Status state={job.state}/><Button variant="secondary" onClick={()=>openInspection({id:job.book_id,title:books.get(job.book_id)?.title||job.book_id})}>Inspect pipeline</Button></div>)}
        {!activeJobs.length&&<p className="py-4 text-sm text-muted-foreground">{updated?'No jobs are processing right now.':'Loading generation status…'}</p>}
      </CardContent></Card></>}
      {(page==='overview'||page==='settings') && <Card className="gap-3 py-4">
        <CardHeader className="px-5"><CardTitle>Integrations</CardTitle></CardHeader>
        <CardContent className="flex flex-wrap gap-2 px-5">
          {data.providers.map(p => <div key={p.name} title={p.detail || p.endpoint} className="flex items-center gap-2 rounded-lg bg-muted px-3 py-2 text-sm"><span className="font-medium">{p.name}</span><Status state={p.healthy===true?'ready':p.healthy===false?'failed':'unknown'}/></div>)}
        </CardContent>
      </Card>}
      {page==='content' && <Card className="gap-4 py-5">
        <CardHeader className="flex flex-wrap items-center justify-between gap-3 px-5 sm:flex-row">
          <div><CardTitle className="text-lg">Content imports</CardTitle><p className="mt-1 text-sm text-muted-foreground">{data.imports.entries.length} Linkding bookmarks · {imports.filter(item => item.input === 'BookOrbit').length} BookOrbit ebooks · {imports.filter(item => item.source_url).length} searchable sources · {imports.filter(needsAttention).length} needing attention</p></div>
          <div className="flex gap-2"><select aria-label="Filter imports" className="h-10 rounded-md border bg-background px-3 text-sm" value={importFilter} onChange={e=>setImportFilter(e.target.value)}><option value="all">All content</option><option value="attention">Needs attention</option><option value="pending">Pending</option><option value="linkding">Linkding</option><option value="bookorbit">BookOrbit</option><option value="paste">Pasted text</option></select></div>
        </CardHeader>
        {data.imports.integration_error && <p className="px-5 text-sm text-destructive" role="status">Import service: {data.imports.integration_error}</p>}
        <CardContent className="px-0"><Table className="content-table"><TableHeader><TableRow><TableHead className="pl-5">Content</TableHead><TableHead>Extraction & import</TableHead><TableHead>Notebook & research</TableHead><TableHead>Generation & publication</TableHead><TableHead>Actions</TableHead></TableRow></TableHeader><TableBody>
          {importRows.map(item => <TableRow key={`${item.input}-${item.id}`} className="align-top"><TableCell className="pl-5 min-w-56 max-w-80 whitespace-normal"><div className="font-medium">{item.title}</div><div className="mt-1 text-xs text-muted-foreground">{item.input}{item.archived ? ' · Archived' : ''}</div><div className="flex flex-wrap gap-1 mt-2"><Link href={item.linkding_url}>Bookmark</Link><Link href={item.url}>Original</Link><Link href={item.bookorbit_url}>BookOrbit</Link></div>{item.tags?.length > 0 && <p className="text-xs text-muted-foreground mt-2">{item.tags.join(', ')}</p>}</TableCell>
            <TableCell data-label="Extraction & import" className="min-w-44 max-w-64 whitespace-normal"><div className="flex flex-wrap gap-1"><Status state={item.render_state}/><Status state={item.import_state}/></div>{item.render_method&&<p className="mt-1 text-xs text-muted-foreground">{item.render_method==='github-readme-api'?'GitHub README recovery':'Firefox render'}</p>}{item.render_error && <p className="mt-2 text-xs text-destructive">{item.render_error}</p>}{item.import_error && <p className="mt-2 text-xs text-destructive">{item.import_error}</p>}{item.retry_at && <p className="mt-1 text-xs text-muted-foreground">Retry {new Date(item.retry_at*1000).toLocaleString()}</p>}</TableCell>
            <TableCell data-label="Notebook & research" className="min-w-44 whitespace-normal"><div className="flex gap-1 flex-wrap"><Link href={item.source_url}>Source</Link><Link href={item.notebook_url}>Notebook</Link></div><p className="mt-1 text-xs text-muted-foreground">{item.source_url ? `${item.research_sources || 0} supplementary sources` : 'Awaiting source'}</p></TableCell>
            <TableCell data-label="Generation & publication" className="min-w-48 whitespace-normal">{item.jobs.map(job => <div key={job.id} className="mb-2"><div className="flex gap-2 items-center"><span className="text-xs capitalize">{job.kind==='audiobook'&&item.input==='Linkding'?'read-aloud':job.kind}</span><JobStatus job={job}/></div>{job.generation_progress&&<p className="text-xs mt-1 text-muted-foreground">{job.generation_progress}</p>}<JobIssue job={job}/>{job.notebook_podcast_urls?.map(url=><Link key={url} href={url}>Notebook podcast</Link>)}</div>)}{item.media.map(media=><Link key={media.id} href={media.url}>{media.target} · {media.kind}</Link>)}</TableCell>
            <TableCell><div className="flex flex-col gap-1">{item.book_id&&<Button size="sm" variant="outline" onClick={()=>openInspection({id:item.book_id,title:item.title})}>Inspect pipeline</Button>}{item.input==='Linkding'&&item.import_state!=='removed'&&<><Button size="sm" variant="outline" disabled={resetting||importBusy===item.id} onClick={()=>retryImport(item.id,'retry')}>Retry import</Button><Button size="sm" variant="ghost" disabled={resetting||importBusy===item.id} onClick={()=>retryImport(item.id,'refresh')}>Refresh content</Button></>}</div></TableCell></TableRow>)}
          {!importRows.length&&<TableRow><TableCell colSpan={5} className="py-8 text-center text-muted-foreground">No matching content</TableCell></TableRow>}
        </TableBody></Table></CardContent>
      </Card>}
      {page==='jobs' && <Card className="gap-4 py-5">
        <CardHeader className="flex flex-wrap items-start justify-between gap-4 px-5 sm:flex-row">
          <div><CardTitle className="text-lg">Generation jobs</CardTitle><p className="mt-1 text-sm text-muted-foreground">{jobs.length} jobs</p></div>
          <div className="flex flex-wrap gap-2">
            <div className="relative"><Search className="absolute left-3 top-2.5 size-4 text-muted-foreground" /><Input className="w-56 pl-9" placeholder="Search content" aria-label="Search content" value={search} onChange={e => setSearch(e.target.value)} /></div>
            <select aria-label="Filter job state" className="h-9 rounded-md border bg-card px-3 text-sm" value={filter} onChange={e => setFilter(e.target.value)}><option value="">All states</option>{states.map(s => <option key={s}>{s}</option>)}</select>
            <select aria-label="Filter media type" className="h-9 rounded-md border bg-card px-3 text-sm" value={kind} onChange={e => setKind(e.target.value)}><option value="">All formats</option><option value="research">Research</option><option value="audiobook">Audiobook</option><option value="podcast">Podcast</option><option value="podcast_series">Podcast series</option></select>
          </div>
        </CardHeader>
        <CardContent className="px-0">
          <Table className="content-table">
            <TableHeader><TableRow><TableHead className="pl-5">Content</TableHead><TableHead>Format & status</TableHead><TableHead>Production links</TableHead><TableHead>Actions</TableHead></TableRow></TableHeader>
            <TableBody>
              {jobs.map(job => {
                const book = books.get(job.book_id)
                const published = data.media.filter(item => item.book_id === job.book_id && item.url)
                const podcastLinks = [...new Set(data.jobs.filter(j => j.book_id === job.book_id).flatMap(j => j.notebook_podcast_urls || []))]
                return <TableRow key={job.id} className="align-top">
                  <TableCell className="min-w-52 max-w-80 whitespace-normal pl-5 py-4"><div className="font-medium leading-snug">{book?.title || job.book_id}</div><div className="mt-1 text-xs text-muted-foreground">{book?.linkding_url ? 'Linkding · ' + book.authors?.join(', ') : book?.authors?.join(', ')}</div><Button size="sm" variant="ghost" onClick={()=>openInspection({id:job.book_id,title:book?.title||job.book_id})}>Inspect pipeline</Button></TableCell>
                  <TableCell data-label="Format & status" className="min-w-48 whitespace-normal py-4"><div className="flex flex-wrap items-center gap-2"><span className="text-sm capitalize">{job.kind === "audiobook" && book?.linkding_url ? "read-aloud" : job.kind.replaceAll('_',' ')}</span><JobStatus job={job}/></div><p className="mt-1 text-xs text-muted-foreground">Attempt {job.attempt}/{job.max_attempts}{job.generation_mode?` · ${modeLabel(job.generation_mode)}`:''}{job.generation_device ? ` · ${job.generation_device}` : ''}</p>{job.generation_progress && <p className="mt-1 text-xs">{job.generation_progress}</p>}<JobIssue job={job}/>{job.not_before && job.state === 'queued' && !waitingForSource(job) && <p className="mt-1 text-xs text-muted-foreground">Retry after {new Date(job.not_before).toLocaleString()}</p>}</TableCell>
                  <TableCell data-label="Production links" className="min-w-72 max-w-xl whitespace-normal py-4"><div className="flex flex-wrap gap-1.5"><Link href={book?.bookorbit_url}>BookOrbit</Link><Link href={book?.linkding_url}>Linkding</Link><Link href={book?.content_url}>Original article</Link><Link href={book?.notebook_source_url}>Source</Link><Link href={book?.notebook_url || job.notebook_url}>Notebook</Link>{podcastLinks.map((url, i) => <Link key={url} href={url}>{podcastLinks.length > 1 ? `Notebook podcast ${i + 1}` : 'Notebook podcast'}</Link>)}{published.map(item => <Link key={item.id} href={item.url}>{item.target === 'audiobookshelf' ? 'Audiobookshelf' : item.target} · {item.kind.replaceAll('_',' ')}</Link>)}</div>{!book?.notebook_url && <p className="mt-1 text-xs text-muted-foreground">Awaiting source import</p>}</TableCell>
                  <TableCell className="py-4 pr-5"><div className="flex flex-wrap gap-1.5">{job.state === 'failed' && <><Button size="sm" variant="outline" disabled={busy || resetting} onClick={() => mutate(`/jobs/${job.id}/retry`)}>Retry</Button><Button size="sm" variant="ghost" disabled={busy || resetting} onClick={() => mutate(`/jobs/${job.id}/retry?force=true`)}>Force retry</Button></>}{!['completed','cancelled'].includes(job.state) && <Button size="sm" variant="ghost" disabled={busy || resetting || job.cancel_requested} onClick={() => mutate(`/jobs/${job.id}/cancel`)}>{job.cancel_requested ? 'Cancelling' : 'Cancel'}</Button>}{['completed','failed','cancelled'].includes(job.state) && <Button size="sm" variant="outline" disabled={busy || resetting} onClick={() => mutate(`/jobs/${job.id}/regenerate`)}>Regenerate</Button>}</div></TableCell>
                </TableRow>
              })}
              {!jobs.length && <TableRow><TableCell colSpan={4} className="py-12 text-center text-muted-foreground">No matching jobs</TableCell></TableRow>}
            </TableBody>
          </Table>
        </CardContent>
      </Card>}
    </main>
    </div>
  </div>
}

createRoot(root).render(<App />)
