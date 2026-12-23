-- Language core: operators, control flow, scoping, closures, multiple results.
local function eq(a, b, msg)
  if a ~= b then
    error((msg or "eq") .. ": expected " .. tostring(b) .. ", got " .. tostring(a), 2)
  end
end

-- arithmetic and number subtypes
eq(1 + 2, 3)
eq(7 / 2, 3.5)
eq(tostring(10 / 2), "5.0")
eq(7 % 3, 1)
eq(-7 % 3, 2)
eq(7 % -3, -2)
eq(5.5 % 2, 1.5)
eq(-5.5 % 2, 0.5)
eq(2 ^ 10, 1024.0)
eq(-2 ^ 2, -4.0)
eq(2 ^ -1, 0.5)
eq(1 == 1.0, true)
eq(1 < 1.5, true)
eq(3 - -3, 6)
eq(- -3, 3)
eq(tostring(3 * 1.0), "3.0")
eq(tostring(-0.0), "-0.0")
eq(1 / 0, math.huge)
eq(-1 / 0, -math.huge)
local nan = 0 / 0
eq(nan ~= nan, true)
eq(math.huge > 1e308, true)
eq(1e2, 100.0)
eq(0x10, 16)
eq(0xff, 255)
eq(.5, 0.5)

-- precedence
eq(2 + 3 * 4, 14)
eq((2 + 3) * 4, 20)
eq(2 ^ 3 ^ 2, 512.0)
eq(not nil == true, true)
eq(1 .. 2 .. 3, "123")
eq("a" .. "b" == "ab", true)
eq(1 + 2 < 4 and 5 or 6, 5)
eq(#"abc" + 1, 4)
eq(-3 ^ 2, -9.0)

-- concatenation of numbers
eq("x" .. 1, "x1")
eq("x" .. 1.5, "x1.5")
eq("x" .. 2.0, "x2.0")
eq(1 .. "", "1")

-- logic
eq(nil and 1, nil)
eq(false or "d", "d")
eq(1 and 2, 2)
eq(nil or false, false)
eq(not 0, false)
local calls = 0
local function bump()
  calls = calls + 1
  return true
end
local _ = true or bump()
local _ = false and bump()
eq(calls, 0, "short circuit")

-- comparison
eq("a" < "b", true)
eq("abc" < "abd", true)
eq("" < "a", true)
eq("Z" < "a", true)
eq(2 <= 2, true)
eq(2 >= 3, false)
eq({} == {}, false)
local t0 = {}
eq(t0 == t0, true)
eq(1 == "1", false)

-- strings
eq(#"hello", 5)
eq("\65\066\x43", "ABC")
eq(
  "a\z
      b",
  "ab"
)
eq("tab\tend", "tab" .. "\t" .. "end")
eq(
  [[long
string]],
  "long\nstring"
)
eq([==[a]]b]==], "a]]b")
eq('\'', "'")

-- while / repeat / numeric for
local n = 0
while n < 10 do
  n = n + 1
end
eq(n, 10)
local r = 0
repeat
  local x = r
  r = r + 1
until x >= 4
eq(r, 5)
local s = 0
for i = 1, 10 do
  s = s + i
end
eq(s, 55)
s = 0
for i = 10, 1, -2 do
  s = s + i
end
eq(s, 30)
s = 0
for i = 1, 2, 0.5 do
  s = s + i
end
eq(s, 4.5)
s = 0
for i = 1, 0 do
  s = s + 1
end
eq(s, 0)
local last
for i = 1, 3 do
  last = i
end
eq(last, 3)
eq(math.type == nil and "absent" or math.type(1), math.type and "integer" or "absent")
for i = 1.0, 3 do
  last = i
end
eq(tostring(last), "3.0")
local ok, err = pcall(function()
  for i = 1, 10, 0 do
  end
end)
eq(ok, false)
eq(err:find("'for' step is zero") ~= nil, true, err)
ok, err = pcall(function()
  for i = "a", 2 do
  end
end)
eq(err:find("bad 'for' initial value %(number expected, got string%)") ~= nil, true, err)

-- break, nested loops
local found
for i = 1, 10 do
  for j = 1, 10 do
    if i * j == 42 then
      found = i .. "x" .. j
      break
    end
  end
  if found then
    break
  end
end
eq(found, "6x7")

-- scoping and shadowing
local x = 1
do
  local x = 2
  eq(x, 2)
end
eq(x, 1)
local x = x + 1
eq(x, 2)

-- closures
local function counter()
  local c = 0
  return function()
    c = c + 1
    return c
  end
end
local c1, c2 = counter(), counter()
c1()
c1()
eq(c1(), 3)
eq(c2(), 1)
local function pair()
  local v = 0
  return function(n)
    v = n
  end, function()
    return v
  end
end
local set, get = pair()
set(42)
eq(get(), 42)
local fs = {}
for i = 1, 3 do
  fs[i] = function()
    return i
  end
end
eq(fs[1]() + fs[2]() + fs[3](), 6, "fresh loop variable per iteration")
local ws = {}
local k = 0
while k < 3 do
  k = k + 1
  local kk = k
  ws[k] = function()
    return kk
  end
end
eq(ws[1]() + ws[3](), 4)
local function rec(n)
  if n == 0 then
    return 0
  end
  return n + rec(n - 1)
end
eq(rec(100), 5050)

-- multiple results
local function three()
  return 1, 2, 3
end
local a, b, c, d = three()
eq(a + b + c, 6)
eq(d, nil)
local t = {three()}
eq(#t, 3)
t = {three(), three()}
eq(#t, 4)
t = {(three())}
eq(#t, 1)
a, b = (three())
eq(b, nil)

-- multiple assignment
local p, q = 1, 2
p, q = q, p
eq(p, 2)
eq(q, 1)
local arr = {10, 20, 30}
local i = 1
i, arr[i] = i + 1, 99
eq(arr[1], 99)
eq(i, 2)

-- tables
local tt = {1, 2, 3, x = 1, ["y z"] = 2, [10] = 3}
eq(#tt, 3)
eq(tt.x + tt["y z"] + tt[10], 6)
tt[1.0] = "one"
eq(tt[1], "one")
tt[4] = 4
eq(#tt, 4)
tt[4] = nil
eq(#tt, 3)
local nested = {a = {b = {c = 5}}}
eq(nested.a.b.c, 5)
tt[-1] = "neg"
eq(tt[-1], "neg")
tt[2 ^ 53] = "big"
eq(tt[2 ^ 53], "big")
ok, err = pcall(function()
  local z = {}
  z[nil] = 1
end)
eq(ok, false)
eq(err:find("index is nil") ~= nil, true, err)
ok, err = pcall(function()
  local z = {}
  z[0 / 0] = 1
end)
eq(err:find("index is NaN") ~= nil, true, err)
local big = {}
for j = 1, 1000 do
  big[j] = j
end
eq(#big, 1000)
for j = 1000, 501, -1 do
  big[j] = nil
end
eq(#big, 500)

-- method calls and string methods
local obj = {v = 3}
function obj:get()
  return self.v
end
function obj.static(n)
  return n * 2
end
eq(obj:get(), 3)
eq(obj.static(4), 8)
eq(("abc"):upper(), "ABC")
local str = "hello"
eq(str:len(), 5)
eq(#str:rep(3), 15)

-- runtime errors carry positions and names
ok, err = pcall(function()
  local u
  u.x = 1
end)
eq(err:find("attempt to index a nil value") ~= nil, true, err)
ok, err = pcall(function()
  undefined_fn()
end)
eq(err:find("attempt to call a nil value %(global 'undefined_fn'%)") ~= nil, true, err)
ok, err = pcall(function()
  return 1 + {}
end)
eq(err:find("attempt to perform arithmetic on a table value") ~= nil, true, err)
ok, err = pcall(function()
  return "a" + 1
end)
eq(
  err:find("attempt to perform arithmetic on a string value") ~= nil or err:find(
    "attempt to add a 'string' with a 'number'"
  ) ~= nil,
  true,
  err
)
ok, err = pcall(function()
  return {} < {}
end)
eq(err:find("attempt to compare two table values") ~= nil, true, err)
ok, err = pcall(function()
  return 1 < "x"
end)
eq(err:find("attempt to compare number with string") ~= nil, true, err)
ok, err = pcall(function()
  return #5
end)
eq(err:find("attempt to get length of a number value") ~= nil, true, err)
ok, err = pcall(function()
  return "a" .. {}
end)
eq(err:find("attempt to concatenate a table value") ~= nil, true, err)
ok, err = pcall(function()
  return 1 % 0
end)
eq(err:find("attempt to perform 'n%%0'") ~= nil, true, err)

print("core ok")
