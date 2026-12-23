-- Standard library: string, patterns, format, table, math, coroutine.
local function eq(a, b, msg)
  if a ~= b then
    error((msg or "eq") .. ": expected " .. tostring(b) .. ", got " .. tostring(a), 2)
  end
end

-- string basics
eq(string.len("abc"), 3)
eq(("hello"):sub(2, 4), "ell")
eq(("hello"):sub(-3), "llo")
eq(("hello"):sub(0), "hello")
eq(("hello"):sub(4, 2), "")
eq(("hello"):sub(-100, 2), "he")
eq(("hello"):sub(2, 100), "ello")
eq(("ab"):rep(3), "ababab")
eq(("ab"):rep(3, ","), "ab,ab,ab")
eq(("ab"):rep(0), "")
eq(("A"):byte(), 65)
local b1, b2, b3 = ("abc"):byte(1, -1)
eq(b1 + b2 + b3, 294)
eq(("abc"):byte(10), nil)
eq(string.char(72, 105), "Hi")
eq(string.char(), "")
eq(("MiXeD"):upper(), "MIXED")
eq(("MiXeD"):lower(), "mixed")
eq(("abc"):reverse(), "cba")
local ok, err = pcall(string.rep)
eq(err:find("bad argument #1 to 'string.rep'") ~= nil, true, err)
ok, err = pcall(string.char, 256)
eq(err:find("value out of range") ~= nil, true, err)

-- find
eq(("hello world"):find("o w"), 5)
local s, e = ("hello"):find("l+")
eq(s, 3)
eq(e, 4)
eq(("hello"):find("xyz"), nil)
s, e = ("a.b"):find(".", 1, true)
eq(s, 2)
s, e = ("hello"):find("")
eq(s, 1)
eq(e, 0)
s, e = ("hello"):find("", 10)
eq(s, nil)
s, e = ("hello"):find("l", -2)
eq(s, 4)
local s1, e1, c1 = ("key=val"):find("(%w+)=")
eq(c1, "key")
eq(("abc"):find("^b"), nil)
eq(("abc"):find("^a"), 1)

-- match
eq(("key = value"):match("(%w+)%s*=%s*(%w+)"), "key")
local k, v = ("key = value"):match("(%w+)%s*=%s*(%w+)")
eq(v, "value")
eq(("2024-01-15"):match("(%d+)-(%d+)-(%d+)"), "2024")
eq(("  trim  "):match("^%s*(.-)%s*$"), "trim")
eq(("abc"):match("()b()"), 2)
eq(("[tag]"):match("%[(.-)%]"), "tag")
eq(("f(a(b)c)d"):match("%b()"), "(a(b)c)")
eq(("THE (quick) fox"):match("%f[%a]%a+", 5), "quick")
eq(("hello hello"):match("(h%a+) %1"), "hello")
eq(("x"):match("y"), nil)
eq(("abc123"):match("%a+"), "abc")
eq(("abc123"):match("%d+"), "123")
eq(("a,b"):match("[^,]+$"), "b")
eq(("0x1F"):match("^0[xX](%x+)$"), "1F")
eq(("aaa"):match("a-"), "")
eq(("aaa"):match("a-$"), "aaa")
eq(("ab"):match("a?b"), "ab")
eq(("b"):match("a?b"), "b")
ok, err = pcall(string.match, "x", "%")
eq(err:find("malformed pattern") ~= nil, true, err)
ok, err = pcall(string.match, "x", "[x")
eq(err:find("missing ']'") ~= nil, true, err)
ok, err = pcall(string.match, "x", "(x")
eq(err:find("unfinished capture") ~= nil, true, err)

-- gmatch
local words = {}
for w in ("one two  three"):gmatch("%a+") do
  words[#words + 1] = w
end
eq(#words, 3)
eq(words[3], "three")
local pairs_found = {}
for key, val in ("a=1, b=2"):gmatch("(%w+)=(%w+)") do
  pairs_found[key] = val
end
eq(pairs_found.b, "2")
local items = 0
for _ in ("a,b,,c"):gmatch("([^,]*)") do
  items = items + 1
end
eq(items, 4)

-- gsub
eq(("hello world"):gsub("o", "0"), "hell0 w0rld")
local r, n = ("hello world"):gsub("o", "0")
eq(n, 2)
r, n = ("abc"):gsub("", "-")
eq(r, "-a-b-c-")
eq(n, 4)
eq(("hello"):gsub("l", "L", 1), "heLlo")
eq(("abc"):gsub("%w", "%0%0"), "aabbcc")
eq(("hello world"):gsub("(%w+) (%w+)", "%2 %1"), "world hello")
eq(("$name is $age"):gsub("%$(%w+)", {name = "Bob", age = 42}), "Bob is 42")
eq(
  ("1 2 3"):gsub("%d", function(d)
    return tonumber(d) * 2
  end),
  "2 4 6"
)
eq(
  ("keep"):gsub("%w+", function()
    return nil
  end),
  "keep"
)
eq(("a b"):gsub("%w", {a = false}), "a b")
eq(("x"):gsub("x", "%%"), "%")
eq(("abc"):gsub("^a", "z"), "zbc")
eq(("aaa"):gsub("^a", "b"), "baa")
ok, err = pcall(string.gsub, "x", "x", "%2")
eq(err:find("invalid capture index") ~= nil, true, err)
ok, err = pcall(string.gsub, "x", "x", {}, "bad")
eq(ok, false)

-- format
eq(string.format("%d", 42), "42")
eq(string.format("%5d|%-5d|%05d", 1, 2, 3), "    1|2    |00003")
eq(string.format("%+d %+d", 5, -5), "+5 -5")
eq(string.format("%x %X %o", 255, 255, 8), "ff FF 10")
eq(string.format("%#x", 255), "0xff")
eq(string.format("%.2f", 3.14159), "3.14")
eq(string.format("%10.3f|", 2.5), "     2.500|")
eq(string.format("%e", 12345.678), "1.234568e+04")
eq(string.format("%g %g %g", 0.1, 1e20, 100), "0.1 1e+20 100")
eq(string.format("%s %s %s", "a", 1, true), "a 1 true")
eq(string.format("%10s|%-10s|", "r", "l"), "         r|l         |")
eq(string.format("%.2s", "abc"), "ab")
eq(string.format("%q", 'a"b\nc'), '"a\\"b\\\nc"')
eq(string.format("%c%c", 72, 105), "Hi")
eq(string.format("100%%"), "100%")
eq(string.format("%5.1f%%", 99.44), " 99.4%")
eq(
  string.format(
    "%s",
    setmetatable({}, {
      __tostring = function()
        return "T"
      end,
    })
  ),
  "T"
)
eq(string.format("%d", 3.0), "3")
ok, err = pcall(string.format, "%d", 3.5)
eq(err:find("number has no integer representation") ~= nil, true, err)
ok, err = pcall(string.format, "%d")
eq(err:find("bad argument #2 to 'string.format'") ~= nil, true, err)
ok, err = pcall(string.format, "%y", 1)
eq(err:find("invalid conversion") ~= nil, true, err)

-- table.insert / remove
local t = {1, 2, 3}
table.insert(t, 4)
eq(#t, 4)
table.insert(t, 1, 0)
eq(t[1], 0)
eq(t[5], 4)
eq(#t, 5)
table.insert(t, 3, 99)
eq(t[3], 99)
eq(t[4], 2)
eq(table.remove(t), 4)
eq(table.remove(t, 1), 0)
eq(#t, 4)
eq(t[1] .. t[2] .. t[3] .. t[4], "199" .. "23")
eq(table.remove({}), nil)
ok, err = pcall(table.insert, {1}, 5, 2)
eq(err:find("position out of bounds") ~= nil, true, err)
ok, err = pcall(table.insert, {1}, 1, 2, 3)
eq(err:find("wrong number of arguments to 'insert'") ~= nil, true, err)
ok, err = pcall(table.insert, nil, 1)
eq(err:find("bad argument #1 to 'table.insert' %(table expected, got nil%)") ~= nil, true, err)
local q = {}
for i = 1, 100 do
  table.insert(q, i)
end
local sum = 0
while #q > 0 do
  sum = sum + table.remove(q, 1)
end
eq(sum, 5050)

-- table.sort
local nums = {5, 2, 8, 1, 9, 3}
table.sort(nums)
eq(table.concat == nil and nums[1] .. nums[6] or nums[1] .. nums[6], "19")
table.sort(nums, function(a, b)
  return a > b
end)
eq(nums[1], 9)
eq(nums[6], 1)
local strs = {"pear", "apple", "fig"}
table.sort(strs)
eq(strs[1], "apple")
eq(strs[3], "pear")
local mixed = {3, 1.5, 2}
table.sort(mixed)
eq(mixed[1], 1.5)
local recs = {}
for i = 1, 50 do
  recs[i] = {k = i % 5, id = i}
end
table.sort(recs, function(a, b)
  return a.k < b.k
end)
for i = 2, 50 do
  assert(recs[i - 1].k <= recs[i].k)
end
ok, err = pcall(table.sort, {1, "x", 2})
eq(err:find("attempt to compare") ~= nil, true, err)
local big = {}
local seed = 7
for i = 1, 1000 do
  seed = (seed * 1103515245 + 12345) % 2147483648
  big[i] = seed % 1000
end
table.sort(big)
for i = 2, 1000 do
  assert(big[i - 1] <= big[i])
end

-- math
eq(math.floor(3.7), 3)
eq(math.floor(-3.5), -4)
eq(math.ceil(3.2), 4)
eq(math.floor(5), 5)
eq(math.abs(-4), 4)
eq(math.abs(-4.5), 4.5)
eq(math.max(1, 5, 3), 5)
eq(math.min(4, 2.5, 3), 2.5)
eq(math.max(2, 2.0), 2)
eq(math.sqrt(16), 4.0)
eq(math.pi > 3.14 and math.pi < 3.15, true)
eq(math.huge > 0, true)
eq(math.sin(0), 0.0)
eq(math.cos(0), 1.0)
eq(math.log(1), 0.0)
eq(math.log(8, 2), 3.0)
eq(math.log(100, 10), 2.0)
eq(math.deg(math.pi), 180.0)
eq(math.rad(180), math.pi)
eq(math.atan(1, 1), math.pi / 4)
for i = 1, 100 do
  local x = math.random(10)
  assert(x >= 1 and x <= 10 and math.floor(x) == x)
  local y = math.random(5, 7)
  assert(y >= 5 and y <= 7)
  local z = math.random()
  assert(z >= 0 and z <= 1)
end
ok, err = pcall(math.random, 2, 1)
eq(err:find("interval is empty") ~= nil, true, err)
ok, err = pcall(math.floor, "x")
eq(err:find("bad argument #1 to 'math.floor' %(number expected, got string%)") ~= nil, true, err)

-- coroutines
local co = coroutine.create(function(a, b)
  eq(a + b, 3)
  local c = coroutine.yield(a * 10)
  local d, e2 = coroutine.yield(c + 1)
  return d + e2
end)
eq(coroutine.status(co), "suspended")
local okr, val = coroutine.resume(co, 1, 2)
eq(okr, true)
eq(val, 10)
okr, val = coroutine.resume(co, 5)
eq(val, 6)
okr, val = coroutine.resume(co, 3, 4)
eq(val, 7)
eq(coroutine.status(co), "dead")
okr, val = coroutine.resume(co)
eq(okr, false)
eq(val, "cannot resume dead coroutine")
local gen = coroutine.wrap(function()
  for i = 1, 3 do
    coroutine.yield(i)
  end
end)
eq(gen() + gen() + gen(), 6)
local failing = coroutine.create(function()
  error("boom")
end)
okr, val = coroutine.resume(failing)
eq(okr, false)
eq(val:find("boom") ~= nil, true)
eq(coroutine.isyieldable(), false)
local inner_yieldable
coroutine.wrap(function()
  inner_yieldable = coroutine.isyieldable()
end)()
eq(inner_yieldable, true)
local self_co
self_co = coroutine.create(function()
  local r, m = coroutine.running()
  eq(r, self_co)
  eq(m, false)
  eq(coroutine.status(self_co), "running")
end)
assert(coroutine.resume(self_co))
-- nested coroutines and status "normal"
local outer
outer = coroutine.create(function()
  local inner = coroutine.create(function()
    return coroutine.status(outer)
  end)
  local _, st = coroutine.resume(inner)
  coroutine.yield(st)
end)
local _, st = coroutine.resume(outer)
eq(st, "normal")
-- yield across pcall inside a coroutine is refused, not silently mangled
local yp = coroutine.create(function()
  local okp, errp = pcall(coroutine.yield, 1)
  return okp, errp
end)
local r1, r2 = coroutine.resume(yp)
eq(r1, true)
-- open upvalues survive switches
local shared = 0
local cw = coroutine.wrap(function()
  local x = 0
  local function bumpx()
    x = x + 1
    return x
  end
  coroutine.yield(bumpx)
  coroutine.yield(x)
end)
local bumper = cw()
bumper()
bumper()
eq(cw(), 2)
-- a producer/consumer pipeline
local function producer()
  return coroutine.create(function()
    for i = 1, 5 do
      coroutine.yield(i)
    end
  end)
end
local total = 0
local p = producer()
while true do
  local okp, x = coroutine.resume(p)
  if not x then
    break
  end
  total = total + x
end
eq(total, 15)
ok, err = pcall(coroutine.resume, 1)
eq(err:find("bad argument #1 to 'coroutine.resume'") ~= nil, true, err)

print("lib ok")
