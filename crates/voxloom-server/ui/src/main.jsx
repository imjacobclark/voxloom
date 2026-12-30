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
  const color = state === 'completed' ? 'bg-emerald-100 text-emerald-800' :
    state === 'failed' ? 'bg-red-100 text-red-800' :
    running.includes(state) ? 'bg-blue-100 text-blue-800' : 'bg-muted text-muted-foreground'
  return <Badge variant="secondary" className={color}>{state.replaceAll('_', ' ')}</Badge>
}

function App() {
  const [data, setData] = useState({ books: [], jobs: [], media: [], providers: [], reset: null })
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
      const [books, jobs, media, providers, reset] = await Promise.all([
        allPages('/books'), allPages('/jobs'), api('/media'), api('/providers?check=true'), api('/library/reset')
      ])
      setData({ books, jobs, media, providers, reset })
      setUpdated(new Date())
      setError('')
    } catch (e) { setError(e.message) }
  }, [])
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
        <CardHeader className="flex flex-wrap items-start justify-between gap-4 px-5 sm:flex-row">
          <div><CardTitle className="text-lg">Generation jobs</CardTitle><p className="mt-1 text-sm text-muted-foreground">{jobs.length} jobs</p></div>
          <div className="flex flex-wrap gap-2">
            <div className="relative"><Search className="absolute left-3 top-2.5 size-4 text-muted-foreground" /><Input className="w-56 pl-9" placeholder="Search content" aria-label="Search content" value={search} onChange={e => setSearch(e.target.value)} /></div>
            <select aria-label="Filter job state" className="h-9 rounded-md border bg-card px-3 text-sm" value={filter} onChange={e => setFilter(e.target.value)}><option value="">All states</option>{states.map(s => <option key={s}>{s}</option>)}</select>
            <select aria-label="Filter media type" className="h-9 rounded-md border bg-card px-3 text-sm" value={kind} onChange={e => setKind(e.target.value)}><option value="">All formats</option><option value="audiobook">Audiobook</option><option value="podcast">Podcast</option><option value="podcast_series">Podcast series</option></select>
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
                  <TableCell className="min-w-52 max-w-80 whitespace-normal pl-5 py-4"><div className="font-medium leading-snug">{book?.title || job.book_id}</div><div className="mt-1 text-xs text-muted-foreground">{book?.linkding_url ? 'Linkding · ' + book.authors?.join(', ') : book?.authors?.join(', ')}</div></TableCell>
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
