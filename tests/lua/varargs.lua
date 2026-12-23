-- Varargs, select, table.pack, table.unpack and table.concat.
local function eq(a, b, msg)
  if a ~= b then
    error((msg or "eq") .. ": expected " .. tostring(b) .. ", got " .. tostring(a), 2)
  end
end

local function count(...)
  return select('#', ...)
end
local function id(...)
  return ...
end
local function first(...)
  local a = ...
  return a
end
local function pair(a, ...)
  return a, select('#', ...)
end

-- counts and passing through, nils included
eq(count(), 0)
eq(count(nil), 1)
eq(count(nil, nil, nil), 3)
eq(count(id(1, nil, 3)), 3)
eq(count(id()), 0)
eq(first(7, 8), 7)
eq(first(), nil)
local a, n = pair(1, 2, 3)
eq(a, 1)
eq(n, 2)
a, n = pair()
eq(a, nil)
eq(n, 0)
a, n = pair(1)
eq(a, 1)
eq(n, 0)

-- truncation: only the last expression expands
eq(count(id(1, 2), 3), 2)
eq(count((id(1, 2, 3))), 1)
local function trunc(...)
  return (...)
end
eq(count(trunc(1, 2, 3)), 1)
eq(count(trunc()), 1)
local function middle(...)
  return ..., "end"
end
eq(count(middle(1, 2, 3)), 2)
eq(select(2, middle(1, 2, 3)), "end")

-- table constructors and local assignment
local function tbl(...)
  return {...}
end
eq(#tbl(1, 2, 3), 3)
eq(#tbl(), 0)
local t = {0, tbl(4, 5)[2], id(6, 7)}
eq(#t, 4)
eq(t[2], 5)
eq(t[4], 7)
local function locals(...)
  local x, y, z = ...
  return x, y, z
end
local x, y, z = locals(1, 2)
eq(x, 1)
eq(y, 2)
eq(z, nil)
local function assign(...)
  local p, q
  p, q = ...
  return p, q
end
x, y = assign("p")
eq(x, "p")
eq(y, nil)

-- fixed parameters survive the frame shift, including as upvalues
local function shifted(a, b, ...)
  local get = function()
    return a + b
  end
  a = a * 10
  return get(), select('#', ...), ...
end
local s1, s2, s3, s4 = shifted(1, 2, "x", "y")
eq(s1, 12)
eq(s2, 2)
eq(s3, "x")
eq(s4, "y")
local function capture(...)
  local args = table.pack(...)
  return function(i)
    return args[i], args.n
  end
end
local c = capture("u", nil, "w")
eq(c(1), "u")
eq(c(2), nil)
eq(c(3), "w")
eq(select(2, c(3)), 3)

-- forwarding through methods, pcall, __call, coroutines and recursion
local obj = {k = 100}
function obj:sum(...)
  local s = self.k
  for i = 1, select('#', ...) do
    s = s + select(i, ...)
  end
  return s
end
eq(obj:sum(1, 2, 3), 106)
eq(obj:sum(), 100)
local ok, v1, v2 = pcall(id, "a", "b")
eq(ok, true)
eq(v1, "a")
eq(v2, "b")
ok, v1 = pcall(
  function(...)
    error(select(2, ...), 0)
  end,
  1,
  "boom"
)
eq(ok, false)
eq(v1, "boom")
local callable = setmetatable({}, {
  __call = function(self, ...)
    return count(...)
  end,
})
eq(callable(1, 2, nil), 3)
local co = coroutine.create(function(...)
  local got = count(...)
  local r1, r2 = coroutine.yield(got, ...)
  return r1, r2, ...
end)
local _, g, y1, y2 = coroutine.resume(co, "m", "n")
eq(g, 2)
eq(y1, "m")
eq(y2, "n")
local _, r1, r2, r3 = coroutine.resume(co, "r", "s")
eq(r1, "r")
eq(r2, "s")
eq(r3, "m")
local gen = coroutine.wrap(function(...)
  for i = 1, select('#', ...) do
    coroutine.yield((select(i, ...)))
  end
end)
eq(gen(5, 6), 5)
eq(gen(), 6)
local function sumall(acc, v, ...)
  if v == nil then
    return acc
  end
  return sumall(acc + v, ...)
end
eq(sumall(0, 1, 2, 3, 4, 5), 15)
local function nested(...)
  local outer = {...}
  return (function(...)
    return #outer, count(...)
  end)(..., ...)
end
local o, i = nested(1, 2)
eq(o, 2)
eq(i, 3)

-- select
eq(select(1, "a", "b"), "a")
eq(select(-1, "a", "b"), "b")
eq(select(-2, "a", "b"), "a")
eq(count(select(3, "a", "b")), 0)
eq(count(select(5, "a", "b")), 0)
eq(select('#'), 0)
eq(pcall(select, 0, 1), false)
eq(pcall(select, -3, 1, 2), false)
eq(pcall(select, nil), false)

-- table.pack and table.unpack
local pk = table.pack()
eq(pk.n, 0)
eq(#pk, 0)
pk = table.pack(1, nil, 3)
eq(pk.n, 3)
eq(pk[1], 1)
eq(pk[3], 3)
eq(count(table.unpack({})), 0)
eq(count(table.unpack({1, 2, 3})), 3)
eq(count(table.unpack({1, 2, 3}, 2)), 2)
eq(count(table.unpack({1, 2, 3}, 2, 5)), 4)
eq(count(table.unpack({1, 2, 3}, 3, 2)), 0)
local u1, u2 = table.unpack({1, 2}, 0, 1)
eq(u1, nil)
eq(u2, 1)
eq(select(2, table.unpack(table.pack(9, 8, 7))), 8)
local proxy = setmetatable({}, {
  __index = function(_, k)
    return k * 2
  end,
  __len = function()
    return 3
  end,
})
local p1, p2, p3 = table.unpack(proxy)
eq(p1, 2)
eq(p2, 4)
eq(p3, 6)
eq(pcall(table.unpack, {}, 1, 1e7), false)

-- table.concat
eq(table.concat({}), "")
eq(table.concat({"a", "b", "c"}), "abc")
eq(table.concat({"a", "b", "c"}, ", "), "a, b, c")
eq(table.concat({1, 2, 3}, "-", 2), "2-3")
eq(table.concat({1, 2, 3}, "-", 2, 2), "2")
eq(table.concat({1, 2, 3}, "-", 3, 2), "")
eq(table.concat({1, 2.5, "x"}, " "), "1 2.5 x")
eq(table.concat(proxy, "+"), "2+4+6")
local okc, ec = pcall(table.concat, {1, {}, 3})
eq(okc, false)
eq(ec, "invalid value (table) at index 2 in table for 'concat'")
okc, ec = pcall(table.concat, {1, 2}, ",", 1, 3)
eq(ec, "invalid value (nil) at index 3 in table for 'concat'")
local parts = {}
for k = 1, 1000 do
  parts[k] = k % 10
end
eq(#table.concat(parts), 1000)
eq(table.concat({id("x", "y")}, "|"), "x|y")

print("varargs ok")
