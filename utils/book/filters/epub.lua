--[[
epub.lua — the EPUB counterpart of book.lua, for the same source
conventions (see book.lua's header comment):

- The first `#` heading (the title) is dropped; the EPUB has a title page.
- `<!-- book: ... -->` directives apply to the following block:
  `caption`/`label` caption code blocks and tables, numbered per chapter
  like the printed book ("Listing 15.3"); `figure` replaces the next
  block (or, with `insert`, adds) an image converted from the TikZ file,
  found under the metadata field `figure-dir` with extension `.svg`;
  `skip` drops the next block; `widths` sets table column widths.
  Other directives (`backmatter`, `clearpage`, `nocaption`) do nothing.
- Quotes with a bold lead-in become boxes: `> **NQL note.** …` a note,
  any other lead-in a definition.
- Code blocks with no known language get the class `plaintext`.
]]

local stringify = pandoc.utils.stringify

local function warn(msg) io.stderr:write('[epub] ' .. msg .. '\n') end

local function parse_directive(raw)
  local body = raw:match('^%s*<!%-%-%s*book:(.-)%-%->%s*$')
  if not body then return nil end
  local d = {}
  for k, v in body:gmatch('([%w_%-]+)%s*=%s*"(.-)"') do d[k] = v end
  local flags = body:gsub('([%w_%-]+)%s*=%s*".-"', '')
  for flag in flags:gmatch('[%w_%-]+') do d[flag] = true end
  return d
end

local function md_inlines(text)
  local doc = pandoc.read(text, 'markdown')
  if #doc.blocks == 0 then return pandoc.Inlines({}) end
  return doc.blocks[1].content
end

local figure_dir = 'figures'
local chapter = 0
local counters = { listing = 0, table = 0, figure = 0 }
local title_seen = false

local function number(kind)
  counters[kind] = counters[kind] + 1
  if chapter == 0 then return tostring(counters[kind]) end
  return chapter .. '.' .. counters[kind]
end

local function caption_div(kind, label, d)
  local name = ({ listing = 'Listing', table = 'Table', figure = 'Figure' })[kind]
  local inl = pandoc.List({ pandoc.Strong({ pandoc.Str(name .. '\u{a0}' .. number(kind)) }),
                            pandoc.Space() })
  inl:extend(md_inlines(d.caption))
  return pandoc.Div({ pandoc.Para(inl) },
    pandoc.Attr(label or '', { kind .. '-caption' }))
end

local function figure_block(d)
  local stem = d.figure:match('([^/]+)%.tikz$') or d.figure
  local src = figure_dir .. '/' .. stem .. '.svg'
  local inl = pandoc.List({ pandoc.Strong({ pandoc.Str('Figure\u{a0}' .. number('figure')) }),
                            pandoc.Space() })
  inl:extend(md_inlines(d.caption or ''))
  local img = pandoc.Image({ pandoc.Str(stringify(md_inlines(d.caption or ''))) }, src)
  return pandoc.Div({
      pandoc.Plain({ img }),
      pandoc.Div({ pandoc.Para(inl) }, pandoc.Attr('', { 'figure-caption' })),
    }, pandoc.Attr(d.label or '', { 'figure' }))
end

local known = { java = true, sql = true, python = true, nql = true }

local function quote_box(bq)
  local first = bq.content[1]
  if first and first.t == 'Para' and first.content[1] and first.content[1].t == 'Strong' then
    local title = stringify(first.content[1]):gsub('%.$', '')
    local rest = pandoc.List()
    for i = 2, #first.content do rest:insert(first.content[i]) end
    while rest[1] and rest[1].t == 'Space' do rest:remove(1) end
    first.content = rest
    local cls = (title == 'NQL note') and 'note' or 'definition'
    local blocks = pandoc.List({ pandoc.Para({ pandoc.Strong({ pandoc.Str(title) }) }) })
    blocks[1] = pandoc.Div({ blocks[1] }, pandoc.Attr('', { 'box-title' }))
    blocks:extend(bq.content)
    return pandoc.Div(blocks, pandoc.Attr('', { cls }))
  end
  return bq
end

local function process(blocks)
  local out = pandoc.List()
  local pending
  for _, b in ipairs(blocks) do
    local d = (b.t == 'RawBlock' and b.format == 'html') and parse_directive(b.text) or nil
    if d then
      if d.figure and d.insert then
        out:insert(figure_block(d))
      elseif not (d.backmatter or d.clearpage) then
        pending = d
      end
    else
      local dh = pending
      pending = nil
      if dh and dh.skip then
        -- dropped
      elseif dh and dh.figure then
        out:insert(figure_block(dh))
      elseif b.t == 'Header' then
        if b.level == 1 and not title_seen then
          title_seen = true
        else
          if b.level == 2 then
            local n = stringify(b.content):match('^(%d+)%.')
            chapter = tonumber(n) or 0
            counters = { listing = 0, table = 0, figure = 0 }
          end
          out:insert(b)
        end
      elseif b.t == 'HorizontalRule' then
        -- dropped: parts are separated by the EPUB's own structure
      elseif b.t == 'CodeBlock' then
        if not known[b.classes[1]] then b.classes = { 'plaintext' } end
        if dh and dh.caption then out:insert(caption_div('listing', dh.label, dh)) end
        out:insert(b)
      elseif b.t == 'Table' then
        if dh and dh.widths then
          local ws = {}
          for w in dh.widths:gmatch('[%d%.]+') do ws[#ws + 1] = tonumber(w) end
          if #ws == #b.colspecs then
            for i, spec in ipairs(b.colspecs) do b.colspecs[i] = { spec[1], ws[i] } end
          end
        end
        if dh and dh.caption then
          local inl = pandoc.List({ pandoc.Strong({ pandoc.Str('Table\u{a0}' .. number('table')) }),
                                    pandoc.Space() })
          inl:extend(md_inlines(dh.caption))
          b.caption = { long = { pandoc.Plain(inl) } }
          if dh.label then b.attr.identifier = dh.label end
        end
        out:insert(b)
      elseif b.t == 'BlockQuote' then
        b.content = process(b.content)
        out:insert(quote_box(b))
      else
        out:insert(b)
      end
    end
  end
  if pending then warn('directive with nothing to apply to') end
  return out
end

function Pandoc(doc)
  if doc.meta['figure-dir'] then figure_dir = stringify(doc.meta['figure-dir']) end
  doc.blocks = process(doc.blocks)
  return doc
end
