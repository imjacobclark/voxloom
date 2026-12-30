import React, { useCallback, useEffect, useMemo, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { AudioLines, BookOpen, ExternalLink, RefreshCw, Search, CircleCheck, CircleAlert, Clock3, Activity } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import './index.css'

const root = document.getElementById('root')
const needsAuth = root.dataset.authRequired === 'true'
const linkdingEnabled = root.dataset.linkdingEnabled === 'true'
const states = ['queued', 'discovered', 'extracting', 'generating', 'validating', 'publishing', 'failed', 'completed', 'cancelled']
const running = ['extracting', 'generating', 'validating', 'publishing']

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
  return <Button asChild size="sm" variant="outline" className="h-7 gap-1.5 text-xs font-normal">
    <a href={href} target="_blank" rel="noopener noreferrer">{children}<ExternalLink className="size-3 text-muted-foreground" /></a>
  </Button>
}

function Status({ state }) {
  const color = ['completed','imported','ready'].includes(state) ? 'bg-emerald-100 text-emerald-800' :
    state === 'failed' ? 'bg-red-100 text-red-800' :
    running.includes(state) || ['running','uploading','verifying'].includes(state) ? 'bg-blue-100 text-blue-800' : 'bg-muted text-muted-foreground'
  return <Badge variant="secondary" className={color}>{state.replaceAll('_', ' ')}</Badge>
}

function PipelineInspector({ book, onClose }) {
  const [pipeline, setPipeline] = useState(null)
  const [selected, setSelected] = useState(null)
  const [detail, setDetail] = useState(null)
  const [error, setError] = useState('')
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
  return <Card className="border-primary/40" id="pipeline-inspector"><CardHeader className="flex flex-row items-start justify-between gap-3"><div><CardTitle>Pipeline · {book.title}</CardTitle><p className="text-sm text-muted-foreground mt-1">Live execution history</p></div><Button variant="outline" onClick={onClose}>Close</Button></CardHeader>
    <CardContent className="space-y-4">
      {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
      <div className="grid gap-4 lg:grid-cols-[minmax(260px,1fr)_minmax(0,2fr)]">
        <div className="space-y-3 max-h-[70vh] overflow-y-auto pr-2">
          {!pipeline && <p className="text-sm text-muted-foreground">Loading pipeline…</p>}
          {pipeline?.input&&<div className="rounded-lg border p-3"><div className="flex justify-between gap-2"><span className="font-medium">Content import</span><Status state="completed"/></div><p className="text-xs text-muted-foreground mt-1">{pipeline.input.linkding_url?'Firefox · Linkding':pipeline.paste?'Pasted text · EPUB':'BookOrbit'} </p><div className="flex flex-wrap gap-1 mt-2"><Link href={pipeline.input.bookorbit_url}>BookOrbit</Link><Link href={pipeline.input.linkding_url}>Bookmark</Link><Link href={pipeline.input.notebook_url}>Notebook</Link><Link href={pipeline.input.notebook_source_url}>Source</Link></div></div>}
          {pipeline?.paste&&<div className="rounded-lg border p-3"><h3 className="font-medium">Text intake</h3><Button variant="outline" size="sm" className="mt-2" onClick={()=>setSelected({paste:pipeline.paste.item.id,step:'original'})}>Original pasted text</Button>{pipeline.paste.steps.map(step=><button key={step.id} type="button" onClick={()=>setSelected({paste:pipeline.paste.item.id,step:step.id})} className="mt-2 w-full rounded-md border px-3 py-2 text-left hover:bg-muted"><div className="flex items-center justify-between gap-1"><span className="text-sm">{step.stage}</span><Status state={step.status}/></div></button>)}</div>}
          {pipeline?.jobs.map(({job,steps}) => <div key={job.id} className="rounded-lg border p-3"><div className="flex items-center justify-between gap-2"><span className="font-medium capitalize">{job.kind.replaceAll('_',' ')}</span><Status state={job.state}/></div>{job.generation_progress&&<p className="text-xs text-muted-foreground mt-1">{job.generation_progress}</p>}{job.failure&&<p className="text-xs text-destructive mt-1">{job.failure.message}</p>}
            {!steps.length&&<p className="text-xs text-muted-foreground mt-3">No recorded steps for this job yet.</p>}
            {steps.map(step=><button key={step.id} type="button" onClick={()=>setSelected({job:job.id,step:step.id})} className={`mt-2 w-full rounded-md border px-3 py-2 text-left hover:bg-muted ${selected?.step===step.id?'bg-muted border-primary':''}`}><div className="flex flex-wrap items-center justify-between gap-1"><span className="text-sm font-medium">{step.stage}</span><Status state={step.status}/></div><p className="text-xs text-muted-foreground mt-1">{step.model || 'Workflow'} · {step.started_at ? new Date(step.started_at).toLocaleTimeString() : ''}</p></button>)}
          </div>)}
          {pipeline?.jobs.length===0&&<p className="text-sm text-muted-foreground">Waiting for generation jobs.</p>}
        </div>
        <div className="rounded-lg border p-4 min-w-0 max-h-[70vh] overflow-y-auto">
          {!detail ? <p className="text-sm text-muted-foreground">{selected?'Loading step…':'Select a step to inspect its model, prompt, input and output.'}</p> : <><div className="flex flex-wrap items-center justify-between gap-2"><h3 className="font-semibold">{detail.stage}</h3><Status state={detail.status}/></div><p className="text-sm text-muted-foreground mt-2">{detail.model || 'Workflow'} · {detail.started_at && new Date(detail.started_at).toLocaleString()}</p>{detail.finished_at&&detail.started_at&&<p className="text-xs text-muted-foreground">Duration {Math.max(0,Math.round((new Date(detail.finished_at)-new Date(detail.started_at))/1000))}s</p>}
          {sections.filter(key=>detail[key]!=null).map(key=>{const content=typeof detail[key]==='string'?detail[key]:JSON.stringify(detail[key],null,2);return <div key={key} className="mt-4"><div className="flex items-center justify-between"><h4 className="text-sm font-medium capitalize">{key}</h4><Button size="sm" variant="ghost" onClick={()=>navigator.clipboard.writeText(content)}>Copy</Button></div><pre className="mt-1 rounded-md bg-muted p-3 text-xs whitespace-pre-wrap break-words font-mono select-text">{content}</pre></div>})}</>}
        </div>
      </div>
    </CardContent></Card>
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
  const [importFilter, setImportFilter] = useState('all')
  const [showImports, setShowImports] = useState(true)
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
  const [bookmarkResult, setBookmarkResult] = useState(null)
  const [bookmarkError, setBookmarkError] = useState('')
  const [savingBookmark, setSavingBookmark] = useState(false)
  const [confirmReset, setConfirmReset] = useState(false)
  const [resetConfirmation, setResetConfirmation] = useState('')
  const resetting = ['running', 'failed'].includes(data.reset?.state)
  async function resetLibrary(event) {
    event.preventDefault()
    setBusy(true)
    try {
      await api('/library/reset', { method: 'POST', body: JSON.stringify({ confirmation: resetConfirmation }) })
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
        body: JSON.stringify({ url: bookmarkUrl.trim(), tags: bookmarkTags.split(',').map(tag => tag.trim()).filter(Boolean) })
      })
      setBookmarkResult(result)
      setBookmarkUrl('')
      setBookmarkTags('')
    } catch (e) {
      setBookmarkError(e.message)
    } finally {
      setSavingBookmark(false)
    }
  }
  const load = useCallback(async () => {
    try {
      const [books, jobs, media, providers, reset, imports, pastes] = await Promise.all([
        allPages('/books'), allPages('/jobs'), api('/media'), api('/providers?check=true'), api('/library/reset'), api('/linkding/imports'),api('/content/pastes')
      ])
      setData({ books, jobs, media, providers, reset, imports, pastes })
      setUpdated(new Date())
      setError('')
    } catch (e) { setError(e.message) }
  }, [])
  async function savePaste(event) {
    event.preventDefault(); setPasteError(''); setPasteMessage(''); setPasteBusy(true)
    try {
      const item=await api('/content/pastes',{method:'POST',body:JSON.stringify({text:pasteText,title:pasteTitle||null,author:pasteAuthor||null,outputs:pasteOutputs})})
      setPasteMessage(`${item.title} · ${item.state}`); setPasteText(''); setPasteTitle(''); setPasteAuthor(''); await load()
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
  return <div className="min-h-screen">
    <header className="border-b bg-card">
      <div className="mx-auto flex max-w-[1600px] flex-wrap items-center justify-between gap-4 px-6 py-4 lg:px-10">
        <div className="flex items-center gap-3">
          <div className="rounded-xl bg-primary p-2.5 text-primary-foreground"><AudioLines className="size-6" /></div>
          <div><h1 className="text-xl font-semibold tracking-tight">Voxloom</h1><p className="text-xs text-muted-foreground">Library production</p></div>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {needsAuth && <><Input aria-label="API token" type="password" placeholder="API token" value={token} onChange={e => setToken(e.target.value)} className="w-44" /><Button variant="outline" onClick={() => {sessionStorage.setItem('voxloom-token', token); setToken(''); load()}}>Use token</Button></>}
          <Button variant="outline" onClick={load}><RefreshCw className="size-4" />Refresh</Button>
          <Button disabled={busy || resetting} onClick={() => mutate('/books/sync')}>Sync library</Button>
          {data.reset?.enabled && <Button variant="outline" disabled={busy || data.reset.state === 'running'} onClick={() => setConfirmReset(true)}>{data.reset.state === 'failed' ? 'Retry library reset' : 'Reset and regenerate'}</Button>}
        </div>
      </div>
    </header>
    <main className="mx-auto max-w-[1600px] space-y-6 px-6 py-8 lg:px-10">
      <div className="flex flex-wrap items-end justify-between gap-2">
        <div><h2 className="text-2xl font-semibold tracking-tight">Production overview</h2><p className="mt-1 text-sm text-muted-foreground">Track saved articles and ebooks through source research, generation and publishing.</p></div>
        <p className="text-xs text-muted-foreground" role="status">{updated ? `Updated ${updated.toLocaleTimeString()}` : 'Connecting…'}</p>
      </div>
      {linkdingEnabled && <Card className="gap-3 py-4">
        <CardHeader className="px-5"><CardTitle>Add a link to Linkding</CardTitle></CardHeader>
        <CardContent className="px-5">
          <form onSubmit={saveBookmark} className="flex flex-col gap-3 lg:flex-row lg:items-end">
            <label className="flex-1 space-y-1.5 text-sm font-medium">URL<Input className="mt-1.5" type="url" required placeholder="https://…" value={bookmarkUrl} onChange={event => setBookmarkUrl(event.target.value)} /></label>
            <label className="w-full space-y-1.5 text-sm font-medium lg:max-w-72">Tags<Input className="mt-1.5" placeholder="research, reading" value={bookmarkTags} onChange={event => setBookmarkTags(event.target.value)} /></label>
            <Button disabled={resetting || savingBookmark || !bookmarkUrl.trim()} type="submit">{savingBookmark ? 'Saving…' : 'Add bookmark'}</Button>
          </form>
          {bookmarkError && <p className="mt-3 text-sm text-destructive" role="alert">{bookmarkError}</p>}
          {bookmarkResult && <div className="mt-3 flex flex-wrap items-center gap-2 text-sm" role="status"><CircleCheck className="size-4 text-emerald-600" />Saved {bookmarkResult.title || 'bookmark'} to Linkding.<Link href={bookmarkResult.linkding_url}>Open bookmark</Link></div>}
        </CardContent>
      </Card>}
      {data.pastes.enabled && <Card className="gap-3 py-4"><CardHeader className="px-5"><CardTitle>Paste text</CardTitle></CardHeader><CardContent className="px-5">
        <form onSubmit={savePaste} className="space-y-3">
          <div className="grid gap-3 md:grid-cols-2"><label className="space-y-1 text-sm">Title (optional)<Input placeholder="Suggested from your text" value={pasteTitle} onChange={e=>setPasteTitle(e.target.value)} /></label><label className="space-y-1 text-sm">Author (optional)<Input value={pasteAuthor} onChange={e=>setPasteAuthor(e.target.value)} /></label></div>
          <label className="block space-y-1 text-sm">Content<textarea required rows={7} value={pasteText} onChange={e=>setPasteText(e.target.value)} placeholder="Paste an article, notes or other text…" className="w-full rounded-md border bg-background p-3 text-sm resize-y focus-visible:ring-2 focus-visible:ring-ring" /></label>
          <div className="flex flex-wrap items-end gap-3"><label className="space-y-1 text-sm">Output<select className="block h-9 rounded-md border bg-card px-3 text-sm" value={pasteOutputs} onChange={e=>setPasteOutputs(e.target.value)}><option value="both">Research, podcast and read-aloud</option><option value="podcast">Research and podcast</option><option value="audiobook">Research and read-aloud</option><option value="research">Research only</option></select></label><Button type="submit" disabled={resetting||pasteBusy||!pasteText.trim()}>{pasteBusy?'Saving…':'Add content'}</Button></div>
          <p className="text-xs text-muted-foreground">Creates a BookOrbit EPUB. The local research model derives public search queries from your content.</p>
          {pasteError&&<p role="alert" className="text-sm text-destructive">{pasteError}</p>}{pasteMessage&&<p role="status" className="text-sm">{pasteMessage}</p>}
        </form>
        {data.pastes.entries.filter(p=>!p.book_id||p.state!=='imported').map(p=><div key={p.id} className="mt-3 rounded-md border p-3 flex flex-wrap gap-2 items-center"><span className="text-sm font-medium">{p.title}</span><Status state={p.state}/>{p.error&&<span className="text-xs text-destructive">{p.error}</span>}{['failed','uploading','verifying'].includes(p.state)&&<Button size="sm" variant="outline" disabled={resetting} onClick={()=>mutate(`/content/pastes/${p.id}/retry`)}>Retry import</Button>}</div>)}
      </CardContent></Card>}
      {inspect&&<PipelineInspector key={inspect.id} book={inspect} onClose={()=>setInspect(null)}/>}
      {error && <div role="alert" className="rounded-lg border border-red-200 bg-red-50 p-4 text-sm text-red-800">{error}</div>}
      {data.reset?.message && <div role="status" className="rounded-lg border bg-card p-4 text-sm">{data.reset.message}</div>}
      {confirmReset && <Card className="border-destructive/50"><CardHeader><CardTitle>Reset and regenerate library</CardTitle></CardHeader><CardContent>
        <p className="mb-4 text-sm text-muted-foreground">Stop generation, remove Voxloom-generated audio, Notebook sources and research notes, and queue the entire library again. Original ebooks, bookmarks and manual Notebook content are preserved.</p>
        <form onSubmit={resetLibrary} className="flex flex-wrap items-end gap-3"><label className="space-y-1 text-sm">Type RESET to confirm<Input value={resetConfirmation} onChange={e => setResetConfirmation(e.target.value)} autoFocus /></label><Button type="submit" variant="destructive" disabled={busy || resetConfirmation !== 'RESET'}>Reset library</Button><Button type="button" variant="outline" onClick={() => {setConfirmReset(false); setResetConfirmation('')}}>Cancel</Button></form>
      </CardContent></Card>}
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-5">
        {stats.map(({label, value, icon: Icon}) => <Card key={label} className="gap-2 py-4"><CardHeader className="flex flex-row items-center justify-between px-5"><CardTitle className="text-sm font-medium text-muted-foreground">{label}</CardTitle><Icon className="size-4 text-muted-foreground" /></CardHeader><CardContent className="px-5"><p className="text-3xl font-semibold tabular-nums">{value}</p></CardContent></Card>)}
      </div>
      <Card className="gap-3 py-4">
        <CardHeader className="px-5"><CardTitle>Integrations</CardTitle></CardHeader>
        <CardContent className="flex flex-wrap gap-2 px-5">
          {data.providers.map(p => <Badge key={p.name} variant="outline" title={p.detail || p.endpoint} className="px-3 py-1.5 font-medium"><span className={`mr-1 size-2 rounded-full ${p.healthy === true ? 'bg-emerald-500' : p.healthy === false ? 'bg-red-500' : 'bg-slate-400'}`} />{p.name}</Badge>)}
        </CardContent>
      </Card>
      <Card className="gap-4 py-5">
        <CardHeader className="flex flex-wrap items-center justify-between gap-3 px-5 sm:flex-row">
          <div><CardTitle className="text-lg">Content imports</CardTitle><p className="mt-1 text-sm text-muted-foreground">{data.imports.entries.length} Linkding bookmarks · {imports.filter(item => item.input === 'BookOrbit').length} BookOrbit ebooks · {imports.filter(item => item.source_url).length} searchable sources · {imports.filter(needsAttention).length} needing attention</p></div>
          <div className="flex gap-2"><select aria-label="Filter imports" className="h-9 rounded-md border bg-card px-3 text-sm" value={importFilter} onChange={e=>setImportFilter(e.target.value)}><option value="all">All content</option><option value="attention">Needs attention</option><option value="pending">Pending</option><option value="linkding">Linkding</option><option value="bookorbit">BookOrbit</option><option value="paste">Pasted text</option></select><Button variant="outline" onClick={()=>setShowImports(!showImports)}>{showImports?'Hide':'Show'}</Button></div>
        </CardHeader>
        {data.imports.integration_error && <p className="px-5 text-sm text-destructive" role="status">Import service: {data.imports.integration_error}</p>}
        {showImports && <CardContent className="px-0"><Table><TableHeader><TableRow><TableHead className="pl-5">Content</TableHead><TableHead>Extraction & import</TableHead><TableHead>Notebook & research</TableHead><TableHead>Generation & publication</TableHead><TableHead>Actions</TableHead></TableRow></TableHeader><TableBody>
          {importRows.map(item => <TableRow key={`${item.input}-${item.id}`} className="align-top"><TableCell className="pl-5 min-w-56 max-w-80 whitespace-normal"><div className="font-medium">{item.title}</div><div className="mt-1 text-xs text-muted-foreground">{item.input}{item.archived ? ' · Archived' : ''}</div><div className="flex flex-wrap gap-1 mt-2"><Link href={item.linkding_url}>Bookmark</Link><Link href={item.url}>Original</Link><Link href={item.bookorbit_url}>BookOrbit</Link></div>{item.tags?.length > 0 && <p className="text-xs text-muted-foreground mt-2">{item.tags.join(', ')}</p>}</TableCell>
            <TableCell className="min-w-44 max-w-64 whitespace-normal"><div className="flex flex-wrap gap-1"><Status state={item.render_state}/><Status state={item.import_state}/></div>{item.render_error && <p className="mt-2 text-xs text-destructive">{item.render_error}</p>}{item.import_error && <p className="mt-2 text-xs text-destructive">{item.import_error}</p>}{item.retry_at && <p className="mt-1 text-xs text-muted-foreground">Retry {new Date(item.retry_at*1000).toLocaleString()}</p>}</TableCell>
            <TableCell className="min-w-44 whitespace-normal"><div className="flex gap-1 flex-wrap"><Link href={item.source_url}>Source</Link><Link href={item.notebook_url}>Notebook</Link></div><p className="mt-1 text-xs text-muted-foreground">{item.source_url ? `${item.research_sources || 0} supplementary sources` : 'Awaiting source'}</p></TableCell>
            <TableCell className="min-w-48 whitespace-normal">{item.jobs.map(job => <div key={job.id} className="mb-2"><div className="flex gap-2 items-center"><span className="text-xs capitalize">{job.kind==='audiobook'&&item.input==='Linkding'?'read-aloud':job.kind}</span><Status state={job.state}/></div>{job.generation_progress&&<p className="text-xs mt-1 text-muted-foreground">{job.generation_progress}</p>}{job.failure&&<p className="text-xs mt-1 text-destructive">{job.failure.message?.slice(0,160)}</p>}{job.notebook_podcast_urls?.map(url=><Link key={url} href={url}>Notebook podcast</Link>)}</div>)}{item.media.map(media=><Link key={media.id} href={media.url}>{media.target} · {media.kind}</Link>)}</TableCell>
            <TableCell><div className="flex flex-col gap-1">{item.book_id&&<Button size="sm" variant="outline" onClick={()=>{setInspect({id:item.book_id,title:item.title});setTimeout(()=>document.getElementById('pipeline-inspector')?.scrollIntoView({behavior:'smooth'}),0)}}>Inspect pipeline</Button>}{item.input==='Linkding'&&item.import_state!=='removed'&&<><Button size="sm" variant="outline" disabled={resetting||importBusy===item.id} onClick={()=>retryImport(item.id,'retry')}>Retry import</Button><Button size="sm" variant="ghost" disabled={resetting||importBusy===item.id} onClick={()=>retryImport(item.id,'refresh')}>Refresh content</Button></>}</div></TableCell></TableRow>)}
          {!importRows.length&&<TableRow><TableCell colSpan={5} className="py-8 text-center text-muted-foreground">No matching content</TableCell></TableRow>}
        </TableBody></Table></CardContent>}
      </Card>
      <Card className="gap-4 py-5">
        <CardHeader className="flex flex-wrap items-start justify-between gap-4 px-5 sm:flex-row">
          <div><CardTitle className="text-lg">Generation jobs</CardTitle><p className="mt-1 text-sm text-muted-foreground">{jobs.length} jobs</p></div>
          <div className="flex flex-wrap gap-2">
            <div className="relative"><Search className="absolute left-3 top-2.5 size-4 text-muted-foreground" /><Input className="w-56 pl-9" placeholder="Search content" aria-label="Search content" value={search} onChange={e => setSearch(e.target.value)} /></div>
            <select aria-label="Filter job state" className="h-9 rounded-md border bg-card px-3 text-sm" value={filter} onChange={e => setFilter(e.target.value)}><option value="">All states</option>{states.map(s => <option key={s}>{s}</option>)}</select>
            <select aria-label="Filter media type" className="h-9 rounded-md border bg-card px-3 text-sm" value={kind} onChange={e => setKind(e.target.value)}><option value="">All formats</option><option value="research">Research</option><option value="audiobook">Audiobook</option><option value="podcast">Podcast</option><option value="podcast_series">Podcast series</option></select>
          </div>
        </CardHeader>
        <CardContent className="px-0">
          <Table>
            <TableHeader><TableRow><TableHead className="pl-5">Content</TableHead><TableHead>Format & status</TableHead><TableHead>Production links</TableHead><TableHead>Actions</TableHead></TableRow></TableHeader>
            <TableBody>
              {jobs.map(job => {
                const book = books.get(job.book_id)
                const published = data.media.filter(item => item.book_id === job.book_id && item.url)
                const podcastLinks = [...new Set(data.jobs.filter(j => j.book_id === job.book_id).flatMap(j => j.notebook_podcast_urls || []))]
                return <TableRow key={job.id} className="align-top">
                  <TableCell className="min-w-52 max-w-80 whitespace-normal pl-5 py-4"><div className="font-medium leading-snug">{book?.title || job.book_id}</div><div className="mt-1 text-xs text-muted-foreground">{book?.linkding_url ? 'Linkding · ' + book.authors?.join(', ') : book?.authors?.join(', ')}</div><Button size="sm" variant="ghost" onClick={()=>{setInspect({id:job.book_id,title:book?.title||job.book_id});setTimeout(()=>document.getElementById('pipeline-inspector')?.scrollIntoView({behavior:'smooth'}),0)}}>Inspect pipeline</Button></TableCell>
                  <TableCell className="min-w-48 whitespace-normal py-4"><div className="flex flex-wrap items-center gap-2"><span className="text-sm capitalize">{job.kind === "audiobook" && book?.linkding_url ? "read-aloud" : job.kind.replaceAll('_',' ')}</span><Status state={job.state} /></div><p className="mt-1 text-xs text-muted-foreground">Attempt {job.attempt}/{job.max_attempts}{job.generation_device ? ` · ${job.generation_device}` : ''}</p>{job.generation_progress && <p className="mt-1 text-xs">{job.generation_progress}</p>}{job.failure && <p className="mt-1 max-w-72 text-xs text-destructive">{job.failure.message}</p>}{job.not_before && job.state === 'queued' && <p className="mt-1 text-xs text-muted-foreground">Retry after {new Date(job.not_before).toLocaleString()}</p>}</TableCell>
                  <TableCell className="min-w-72 max-w-xl whitespace-normal py-4"><div className="flex flex-wrap gap-1.5"><Link href={book?.bookorbit_url}>BookOrbit</Link><Link href={book?.linkding_url}>Linkding</Link><Link href={book?.content_url}>Original article</Link><Link href={book?.notebook_source_url}>Source</Link><Link href={book?.notebook_url || job.notebook_url}>Notebook</Link>{podcastLinks.map((url, i) => <Link key={url} href={url}>{podcastLinks.length > 1 ? `Notebook podcast ${i + 1}` : 'Notebook podcast'}</Link>)}{published.map(item => <Link key={item.id} href={item.url}>{item.target === 'audiobookshelf' ? 'Audiobookshelf' : item.target} · {item.kind.replaceAll('_',' ')}</Link>)}</div>{!book?.notebook_url && <p className="mt-1 text-xs text-muted-foreground">Awaiting source import</p>}</TableCell>
                  <TableCell className="py-4 pr-5"><div className="flex flex-wrap gap-1.5">{job.state === 'failed' && <><Button size="sm" variant="outline" disabled={busy || resetting} onClick={() => mutate(`/jobs/${job.id}/retry`)}>Retry</Button><Button size="sm" variant="ghost" disabled={busy || resetting} onClick={() => mutate(`/jobs/${job.id}/retry?force=true`)}>Force retry</Button></>}{!['completed','cancelled'].includes(job.state) && <Button size="sm" variant="ghost" disabled={busy || resetting || job.cancel_requested} onClick={() => mutate(`/jobs/${job.id}/cancel`)}>{job.cancel_requested ? 'Cancelling' : 'Cancel'}</Button>}{['completed','failed','cancelled'].includes(job.state) && <Button size="sm" variant="outline" disabled={busy || resetting} onClick={() => mutate(`/jobs/${job.id}/regenerate`)}>Regenerate</Button>}</div></TableCell>
                </TableRow>
              })}
              {!jobs.length && <TableRow><TableCell colSpan={4} className="py-12 text-center text-muted-foreground">No matching jobs</TableCell></TableRow>}
            </TableBody>
          </Table>
        </CardContent>
      </Card>
    </main>
  </div>
}

createRoot(root).render(<App />)
