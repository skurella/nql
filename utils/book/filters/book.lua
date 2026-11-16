--[[
book.lua — turn a repo Markdown document into book-shaped LaTeX.

Structure of the source document (the conventions this filter relies on):

  # Title                         dropped; the title comes from book.yaml
  <paragraphs>                    placed on the imprint page
  ## Preface-like chapters        front matter, unnumbered
  # Part I — Title                \part{Title}; starts the main matter
  ## 12. Chapter title            \chapter, numbered by LaTeX (the written
                                  number is checked and removed)
  ### 12.3 Section title          \section, likewise
  ---                             horizontal rules are dropped

Directives are HTML comments, invisible when the Markdown is rendered on
GitHub. Each applies to the block that follows it:

  <!-- book: caption="..." label="lst:x" -->    caption a code block or table
  <!-- book: widths="0.3 0.7" -->               relative table column widths
  <!-- book: figure="figures/x.tikz" caption="..." label="fig:x" -->
                                                replace the next block (an
                                                ASCII diagram) with a TikZ
                                                figure; or stand alone if
                                                followed by nothing to replace
                                                (add `insert`)
  <!-- book: backmatter -->                     start the back matter
  <!-- book: skip -->                           drop the next block
  <!-- book: nocaption -->                      no caption, on purpose
  <!-- book: clearpage -->                      force a page break

Values are double-quoted; captions are Markdown and must not contain `"`.
"Chapter 11.4" and "Chapters 3" in running text become links.
]]

local stringify = pandoc.utils.stringify

local function latex(s) return pandoc.RawBlock('latex', s) end
local function ilatex(s) return pandoc.RawInline('latex', s) end

local function warn(msg)
  io.stderr:write('[book] ' .. msg .. '\n')
end

-- ------------------------------------------------------------------ helpers

local function to_latex_inlines(inlines)
  local doc = pandoc.Pandoc({ pandoc.Plain(inlines) })
  local out = pandoc.write(doc, 'latex')
  return (out:gsub('%s+$', ''))
end

local function md_inlines(text)
  local doc = pandoc.read(text, 'markdown')
  if #doc.blocks == 0 then return {} end
  return doc.blocks[1].content
end

local function parse_directive(raw)
  local body = raw:match('^%s*<!%-%-%s*book:(.-)%-%->%s*$')
  if not body then return nil end
  local d = {}
  for k, v in body:gmatch('([%w_%-]+)%s*=%s*"(.-)"') do d[k] = v end
  local flags = body:gsub('([%w_%-]+)%s*=%s*".-"', '')
  for flag in flags:gmatch('[%w_%-]+') do d[flag] = true end
  return d
end

-- Escape text for LaTeX and allow line breaks after punctuation, so that
-- long inline code can wrap inside narrow table columns.
local escapes = {
  ['\\'] = '\\textbackslash{}', ['{'] = '\\{', ['}'] = '\\}', ['$'] = '\\$',
  ['&'] = '\\&', ['#'] = '\\#', ['^'] = '\\^{}', ['_'] = '\\_',
  ['%'] = '\\%', ['~'] = '\\textasciitilde{}',
}
-- Long code may break after a dot or a slash that is followed by more
-- code, and after an opening parenthesis, and inside a long (14+ characters) camelCase word; short code (16 characters or fewer) never breaks, not even at
-- its spaces.
local breakafter = { ['.'] = true, ['/'] = true, ['('] = true }

local function code_latex(text)
  local chars = {}
  for _, cp in utf8.codes(text) do chars[#chars + 1] = utf8.char(cp) end
  local short = #chars <= 16
  -- Length of the identifier run each character belongs to.
  local runlen, i = {}, 1
  while i <= #chars do
    local j = i
    while j <= #chars and chars[j]:match('^[%w_]$') do j = j + 1 end
    if j == i then runlen[i] = 0; i = i + 1
    else for k = i, j - 1 do runlen[k] = j - i end; i = j end
  end
  local out = {}
  local in_string = false
  for k, ch in ipairs(chars) do
    if ch == '"' then in_string = not in_string end
    if ch == ' ' and (short or in_string) then
      out[#out + 1] = '~'
    elseif ch == '-' then
      out[#out + 1] = '\\mbox{-}'                 -- no break after a hyphen
    else
      out[#out + 1] = escapes[ch] or ch
    end
    local nxt = chars[k + 1] or ''
    if not short and not in_string and k > 3 and k < #chars - 2 then
      if (breakafter[ch] and nxt:match('[%w_]'))
         or (runlen[k] >= 14 and ch:match('%l') and nxt:match('%u')) then
        out[#out + 1] = '\\allowbreak{}'
      end
    end
  end
  local body = table.concat(out)
  if short then body = '\\mbox{' .. body .. '}' end
  return '\\code{' .. body .. '}'
end

-- ------------------------------------------------------------------ numbering

local state = {
  matter = 'front',      -- front | main | back
  title_seen = false,
  chapter = 0,
  section = 0,
  ids = {},              -- "11" / "11.4" -> heading identifier
  uncaptioned = 0,
}

local roman = { I = 1, II = 2, III = 3, IV = 4, V = 5, VI = 6, VII = 7, VIII = 8, IX = 9, X = 10 }

local function strip_number(header, pattern)
  local first = header.content[1]
  if first and first.t == 'Str' then
    local num = first.text:match(pattern)
    if num then
      local rest = pandoc.List()
      for i = 2, #header.content do rest:insert(header.content[i]) end
      while rest[1] and rest[1].t == 'Space' do rest:remove(1) end
      header.content = rest
      return num
    end
  end
  return nil
end

local function handle_header(h)
  local out = {}
  if h.level == 1 then
    local text = stringify(h.content)
    local numeral, title = text:match('^Part%s+([IVX]+)%s*[—%-:]+%s*(.+)$')
    if numeral then
      if state.matter == 'front' then
        out[#out + 1] = latex('\\mainmatter')
        state.matter = 'main'
      end
      h.content = md_inlines(title)
      if not roman[numeral] then warn('unknown part numeral ' .. numeral) end
      out[#out + 1] = h
      return out
    end
    if not state.title_seen then
      state.title_seen = true
      return {}                         -- the document title
    end
    warn('level-1 heading that is not a part: ' .. text)
    out[#out + 1] = h
    return out
  end

  if h.level == 2 then
    if state.matter == 'main' then
      local written = strip_number(h, '^(%d+)%.?$')
      state.chapter = state.chapter + 1
      state.section = 0
      if written and tonumber(written) ~= state.chapter then
        warn(('chapter written as %s is number %d'):format(written, state.chapter))
      end
      state.ids[tostring(state.chapter)] = h.identifier
    end
    out[#out + 1] = h
    return out
  end

  if h.level == 3 then
    -- Keep a section heading with at least a few lines of what follows.
    out[#out + 1] = latex('\\Needspace{8\\baselineskip}')
  end
  if h.level == 3 and state.matter == 'main' then
    local written = strip_number(h, '^(%d+%.%d+)$')
    state.section = state.section + 1
    local expected = state.chapter .. '.' .. state.section
    if written and written ~= expected then
      warn(('section written as %s is number %s'):format(written, expected))
    end
    state.ids[expected] = h.identifier
  end
  out[#out + 1] = h
  return out
end

-- ------------------------------------------------------------------ blocks

local known_languages = { java = true, sql = true, python = true, nql = true }

local function handle_code(cb, d)
  local out = {}
  local lang = cb.classes[1]
  if not known_languages[lang] then
    cb.classes = { 'plaintext' }
  end
  if d and d.caption then
    -- Short listings move whole to the next page rather than split.
    local _, nlines = cb.text:gsub('\n', '')
    nlines = nlines + 1
    local keep = nlines <= 14 and nlines + 1 or 8
    out[#out + 1] = latex(('\\booklisting{%s}{%s}{%d}'):format(
      to_latex_inlines(md_inlines(d.caption)), d.label or '', keep))
  else
    state.uncaptioned = state.uncaptioned + 1
    warn('code block without caption: ' .. (cb.text:sub(1, 50):gsub('\n', ' ')))
    out[#out + 1] = latex('\\booklistingnocap')
  end
  local _, total = cb.text:gsub('\n', '')
  out[1].text = ('\\def\\booklistinglines{%d}'):format(total + 1) .. out[1].text
  out[#out + 1] = cb
  return out
end

local function figure_block(d)
  local cap = d.caption and to_latex_inlines(md_inlines(d.caption)) or ''
  local f = io.open(d.figure, 'r')
  local body
  if f then
    f:close()
    body = '\\input{' .. d.figure .. '}\n'
  else
    warn('missing figure ' .. d.figure)
    body = '\\fbox{\\parbox{0.8\\textwidth}{\\centering\\ttfamily missing: '
      .. d.figure:gsub('_', '\\_') .. '}}\n'
  end
  local s = '\\begin{figure}[' .. (d.placement or 'tbp') .. ']\n\\centering\n' .. body
  if cap ~= '' then s = s .. '\\caption{' .. cap .. '}' end
  if d.label then s = s .. '\\label{' .. d.label .. '}' end
  return latex(s .. '\n\\end{figure}')
end

local function handle_table(tbl, d)
  if d and d.widths then
    local ws = {}
    for w in d.widths:gmatch('[%d%.]+') do ws[#ws + 1] = tonumber(w) end
    if #ws ~= #tbl.colspecs then
      warn('widths has ' .. #ws .. ' values for ' .. #tbl.colspecs .. ' columns')
    else
      for i, spec in ipairs(tbl.colspecs) do
        tbl.colspecs[i] = { spec[1], ws[i] }
      end
    end
  end
  if d and d.caption then
    local inl = md_inlines(d.caption)
    if d.label then table.insert(inl, ilatex('\\label{' .. d.label .. '}')) end
    tbl.caption = { long = { pandoc.Plain(inl) } }
  elseif not (d and d.nocaption) then
    warn('table without caption')
  end
  return { tbl }
end

local function handle_blockquote(bq)
  -- A quote that starts with a bold lead-in becomes a titled box:
  -- "NQL note." -> note box, anything else -> definition box.
  local first = bq.content[1]
  if first and first.t == 'Para' and first.content[1] and first.content[1].t == 'Strong' then
    local title = stringify(first.content[1]):gsub('%.$', '')
    local rest = pandoc.List()
    for i = 2, #first.content do rest:insert(first.content[i]) end
    while rest[1] and rest[1].t == 'Space' do rest:remove(1) end
    first.content = rest
    local env = (title == 'NQL note') and 'booknote' or 'bookdefinition'
    local blocks = { latex('\\begin{' .. env .. '}{' .. title .. '}') }
    for _, b in ipairs(bq.content) do blocks[#blocks + 1] = b end
    blocks[#blocks + 1] = latex('\\end{' .. env .. '}')
    return blocks
  end
  local blocks = { latex('\\begin{bookquote}') }
  for _, b in ipairs(bq.content) do blocks[#blocks + 1] = b end
  blocks[#blocks + 1] = latex('\\end{bookquote}')
  return blocks
end

local imprint = pandoc.List()

-- A paragraph that is only bold text ("**Flink SQL.**") is a minor heading;
-- a paragraph that starts with bold text ("**Problem.** ...") gets a run-in
-- lead-in. Both start flush left.
local function handle_para(p, after_minor)
  local c = p.content
  local first = c[1]
  if first and first.t == 'Strong' then
    local rest_is_empty = true
    for i = 2, #c do
      if c[i].t ~= 'Space' and c[i].t ~= 'SoftBreak' then rest_is_empty = false end
    end
    if rest_is_empty then
      local title = to_latex_inlines(first.content):gsub('%.$', '')
      return { latex('\\bookminorhead{' .. title .. '}') }, true
    end
    local lead = to_latex_inlines(first.content)
    local rest = pandoc.List({ ilatex('\\noindent\\leadin{' .. lead .. '}') })
    for i = 2, #c do rest:insert(c[i]) end
    p.content = rest
    return { p }, false
  end
  if after_minor then
    table.insert(p.content, 1, ilatex('\\noindent '))
  end
  return { p }, false
end

local function process(blocks, top)
  local out = pandoc.List()
  local pending = nil
  local after_minor = false
  for _, b in ipairs(blocks) do
    local d = (b.t == 'RawBlock' and b.format == 'html') and parse_directive(b.text) or nil
    if d then
      if d.backmatter then
        out:insert(latex('\\backmatter'))
        state.matter = 'back'
      elseif d.clearpage then
        out:insert(latex('\\clearpage'))
      elseif d.figure and d.insert then
        out:insert(figure_block(d))
      else
        pending = d
      end
    else
      local d_here = pending
      pending = nil
      local res
      if d_here and d_here.skip then
        res = {}
      elseif d_here and d_here.figure then
        res = { figure_block(d_here) }
      elseif b.t == 'Header' then
        res = top and handle_header(b) or { b }
      elseif b.t == 'HorizontalRule' then
        res = {}
      elseif b.t == 'Para' then
        local was_minor = after_minor
        res, after_minor = handle_para(b, was_minor)
        goto emit
      elseif b.t == 'CodeBlock' then
        res = handle_code(b, d_here)
      elseif b.t == 'Table' then
        res = handle_table(b, d_here)
      elseif b.t == 'BlockQuote' then
        b.content = process(b.content, false)
        res = handle_blockquote(b)
      elseif b.t == 'BulletList' or b.t == 'OrderedList' then
        for i, item in ipairs(b.content) do b.content[i] = process(item, false) end
        res = { b }
      else
        res = { b }
      end
      after_minor = false
      ::emit::
      -- Blocks between the title and the first chapter go to the imprint page.
      if top and state.title_seen and state.matter == 'front' and #imprint >= 0
         and not state.first_chapter_seen and b.t ~= 'Header' then
        for _, r in ipairs(res) do imprint:insert(r) end
        res = {}
      end
      if top and b.t == 'Header' and b.level == 2 then state.first_chapter_seen = true end
      for _, r in ipairs(res) do out:insert(r) end
    end
  end
  if pending then warn('directive at end of block list has nothing to apply to') end
  return out
end

-- ------------------------------------------------------------------ inlines

local function link_chapter_refs(inlines)
  local out = pandoc.List()
  local i = 1
  while i <= #inlines do
    local el = inlines[i]
    local nxt, num = inlines[i + 1], inlines[i + 2]
    if el.t == 'Str' and el.text:match('Chapters?$') and nxt and nxt.t == 'Space'
       and num and num.t == 'Str' then
      local n, rest = num.text:match('^(%d+%.%d+)(.*)$')
      if not n then n, rest = num.text:match('^(%d+)(.*)$') end
      if n and state.ids[n] then
        out:insert(el)
        out:insert(nxt)
        out:insert(pandoc.Link({ pandoc.Str(n) }, '#' .. state.ids[n]))
        if rest ~= '' then out:insert(pandoc.Str(rest)) end
        i = i + 3
        goto continue
      end
    end
    out:insert(el)
    i = i + 1
    ::continue::
  end
  return out
end

local function inline_filter()
  return {
    Code = function(c) return ilatex(code_latex(c.text)) end,
    Inlines = link_chapter_refs,
    Link = function(l)
      -- No links inside links: flatten any nested link we created.
      l.content = l.content:walk({ Link = function(inner) return inner.content end })
      return l
    end,
  }
end

-- Text between a part heading and its first chapter goes on the part page.
local function part_preambles(blocks)
  local out = pandoc.List()
  local i = 1
  while i <= #blocks do
    local b = blocks[i]
    if b.t == 'Header' and b.level == 1 then
      local pre = pandoc.List()
      local j = i + 1
      while j <= #blocks and blocks[j].t ~= 'Header' do
        pre:insert(blocks[j])
        j = j + 1
      end
      if #pre > 0 then
        local tex = pandoc.write(pandoc.Pandoc(pre), 'latex')
        out:insert(latex('\\setpartpreamble[u][0.9\\textwidth]{\\vspace{10mm}'
          .. '{\\small\\setlength{\\parindent}{0pt}\\setlength{\\parskip}{0.5\\baselineskip}'
          .. tex .. '\\par}}'))
      end
      out:insert(b)
      i = j
    else
      out:insert(b)
      i = i + 1
    end
  end
  return out
end

-- Keep the paragraph that introduces a listing or table on the same page
-- as the caption and the first lines of what it introduces.
local function keep_leadins(blocks)
  local out = pandoc.List()
  for i, b in ipairs(blocks) do
    local nxt = blocks[i + 1]
    local intro = nxt and nxt.t == 'RawBlock'
      and nxt.text:match('\\booklisting[{n]')
      -- Not before tables: a page break that is still pending when a
      -- longtable starts is taken by longtable, which then repeats its
      -- header at the top of the new page.
    if intro and (b.t == 'Para' or (b.t == 'RawBlock' and b.text:match('^\\bookminorhead'))) then
      -- Lines of the paragraph, plus the space the listing itself asks
      -- for (its third argument: code lines at 10.1pt, plus 4 lines).
      local lines = math.ceil(#pandoc.utils.stringify(b) / 68) + 1
      local keep = tonumber(nxt.text:match('}{(%d+)}$')) or 8
      local need = lines + math.ceil(keep * 10.1 / 12.4) + 5
      -- If a heading introduces the paragraph, keep the heading too.
      local at = #out + 1
      while at > 1 and (out[at - 1].t == 'Header'
          or (out[at - 1].t == 'RawBlock' and out[at - 1].text:match('^\\Needspace'))) do
        at = at - 1
      end
      if at <= #out then need = need + 3 end
      out:insert(at, latex(('\\Needspace{%d\\baselineskip}'):format(need)))
    end
    out:insert(b)
  end
  return out
end

-- Write a table as LaTeX and forbid page breaks after some rows (longtable's
-- \\*): a table of up to 8 rows never splits, a long one keeps at least two rows on
-- each side of a break.
local function table_latex(tbl)
  local tex = pandoc.write(pandoc.Pandoc({ tbl }), 'latex')
  local head, body, tail = tex:match('^(.-\\endlastfoot\n)(.-)(\\end{longtable}.*)$')
  if not body then return latex(tex) end
  local rows = {}
  for row in body:gmatch('(.-\\\\)\n') do rows[#rows + 1] = row end
  local n = #rows
  for i = 1, n do                      -- also the last row: no break before the foot
    if n <= 8 or i <= 2 or i >= n - 2 then
      rows[i] = rows[i]:gsub('\\\\$', '\\\\*')
    end
  end
  -- The closing rule goes after the last row rather than in the last foot:
  -- longtable can break before a foot, leaving it (and a repeated header)
  -- alone on the next page.
  head = head:gsub('\\bottomrule\\noalign{}\n\\endlastfoot', '\\endlastfoot')
  return latex(head .. table.concat(rows, '\n') .. '\n\\bottomrule\\noalign{}\n' .. tail)
end

function Pandoc(doc)
  local body = keep_leadins(part_preambles(process(doc.blocks, true)))
  local front = pandoc.List({
    latex('\\frontmatter'),
    latex('\\booktitlepage'),
  })
  local imprint_tex = pandoc.write(pandoc.Pandoc(imprint), 'latex')
  front:insert(latex('\\bookimprint{' .. imprint_tex .. '}'))
  front:insert(latex('\\tableofcontents'))
  front:extend(body)
  local result = pandoc.Pandoc(front, doc.meta)
  result = result:walk(inline_filter())
  local blocks = pandoc.List()
  for _, b in ipairs(result.blocks) do
    blocks:insert(b.t == 'Table' and table_latex(b) or b)
  end
  result.blocks = blocks
  if state.uncaptioned > 0 then
    warn(state.uncaptioned .. ' code block(s) without caption')
  end
  return result
end
