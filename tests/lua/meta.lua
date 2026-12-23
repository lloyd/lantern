-- Metatables, metamethods, pcall and error values.
local function eq(a, b, msg)
  if a ~= b then
    error((msg or "eq") .. ": expected " .. tostring(b) .. ", got " .. tostring(a), 2)
  end
end

local V = {}
V.__index = V
V.__add = function(a, b)
  return setmetatable({x = a.x + b.x}, V)
end
V.__sub = function(a, b)
  return setmetatable({x = a.x - b.x}, V)
end
V.__mul = function(a, b)
  if type(b) == "number" then
    return setmetatable({x = a.x * b}, V)
  end
  return setmetatable({x = a * b.x}, V)
end
V.__div = function(a, b)
  return "div"
end
V.__mod = function(a, b)
  return "mod"
end
V.__pow = function(a, b)
  return "pow"
end
V.__unm = function(a)
  return setmetatable({x = -a.x}, V)
end
V.__eq = function(a, b)
  return a.x == b.x
end
V.__lt = function(a, b)
  return a.x < b.x
end
V.__le = function(a, b)
  return a.x <= b.x
end
V.__len = function(a)
  return a.x
end
V.__concat = function(a, b)
  local ax = type(a) == "table" and a.x or a
  local bx = type(b) == "table" and b.x or b
  return ax .. "|" .. bx
end
V.__call = function(self, y)
  return self.x + y
end
V.__tostring = function(self)
  return "V(" .. self.x .. ")"
end
function V.new(x)
  return setmetatable({x = x}, V)
end
function V:double()
  return V.new(self.x * 2)
end

local a, b = V.new(1), V.new(2)
eq((a + b).x, 3)
eq((b - a).x, 1)
eq((a * 5).x, 5)
eq((5 * a).x, 5)
eq(a / b, "div")
eq(a % b, "mod")
eq(a ^ b, "pow")
eq((-a).x, -1)
eq(a == V.new(1), true)
eq(a ~= b, true)
eq(a < b, true)
eq(a <= b, true)
eq(b > a, true)
eq(b >= a, true)
eq(#b, 2)
eq(a .. b, "1|2")
eq(a .. "s", "1|s")
eq("s" .. a, "s|1")
eq(1 .. a .. 2, "11|2")
eq(a(10), 11)
eq(tostring(a), "V(1)")
eq(a:double().x, 2)
eq(getmetatable(a), V)
eq(getmetatable("x") == nil or type(getmetatable("x")) == "table", true)

-- __index chains and functions
local base = {
  greet = function()
    return "hi"
  end,
}
local mid = setmetatable({}, {__index = base})
local top = setmetatable({}, {__index = mid})
eq(top.greet(), "hi")
local dyn = setmetatable({}, {
  __index = function(t, k)
    return k .. "!"
  end,
})
eq(dyn.foo, "foo!")
eq(rawget(dyn, "foo"), nil)

-- __newindex
local log = {}
local proxy = setmetatable({}, {
  __newindex = function(t, k, v)
    log[#log + 1] = k
    rawset(t, k, v)
  end,
})
proxy.a = 1
proxy.a = 2
eq(#log, 1)
eq(proxy.a, 2)
local store = {}
local redirect = setmetatable({}, {__newindex = store})
redirect.z = 9
eq(store.z, 9)
eq(rawget(redirect, "z"), nil)

-- rawequal, rawset, rawget
eq(rawequal(a, V.new(1)), false)
eq(rawequal(a, a), true)
local rs = setmetatable({}, {
  __newindex = function()
    error("no")
  end,
})
rawset(rs, "k", 1)
eq(rs.k, 1)

-- __eq only for same types
local e1 = setmetatable({}, {
  __eq = function()
    return true
  end,
})
eq(e1 == {}, true)
eq(e1 == 1, false)

-- pcall and error
local ok, err = pcall(error, "plain")
eq(ok, false)
eq(err, "plain")
ok, err = pcall(function()
  error("lvl")
end)
eq(err:match(":%d+: lvl$") ~= nil, true, err)
ok, err = pcall(function()
  error("nolvl", 0)
end)
eq(err, "nolvl")
ok, err = pcall(function()
  error({code = 7})
end)
eq(type(err), "table")
eq(err.code, 7)
ok, err = pcall(function()
  error()
end)
eq(err, nil)
local r1, r2, r3 = pcall(function()
  return 1, 2
end)
eq(r1, true)
eq(r2, 1)
eq(r3, 2)
eq(select == nil, select == nil)
ok, err = pcall(pcall)
eq(ok, false)
local o1, o2, o3 = pcall(pcall, error, "x")
eq(o1, true)
eq(o2, false)
eq(o3, "x")
ok, err = pcall(function()
  local t = setmetatable({}, {
    __index = function()
      error("deep")
    end,
  })
  return t.x
end)
eq(err:find("deep") ~= nil, true)
local function thrower()
  error("inner", 2)
end
ok, err = pcall(function()
  thrower()
end)
eq(err:match("^[^:]+:%d+: inner$") ~= nil, true, err)
ok, err = pcall(nil)
eq(ok, false)
eq(err:find("attempt to call a nil value") ~= nil, true, err)

-- assert
eq(assert(1, "m"), 1)
ok, err = pcall(assert, false, "custom")
eq(err, "custom")
ok, err = pcall(assert, nil)
eq(err, "assertion failed!")
ok, err = pcall(assert, false, {1})
eq(type(err), "table")

-- error in a metamethod unwinds cleanly
local bad = setmetatable({}, {
  __add = function()
    error("addfail")
  end,
})
ok, err = pcall(function()
  return bad + 1
end)
eq(ok, false)
eq(err:find("addfail") ~= nil, true)
local after = 0
for i = 1, 3 do
  after = after + i
end
eq(after, 6)

-- tostring / tonumber / type
eq(tostring(nil), "nil")
eq(tostring(true), "true")
eq(tostring(12), "12")
eq(tostring(1.25), "1.25")
eq(tostring(-7), "-7")
eq(tonumber("42"), 42)
eq(tonumber("  42  "), 42)
eq(tonumber("0x1F"), 31)
eq(tonumber("1e2"), 100.0)
eq(tonumber("5."), 5.0)
eq(tonumber(".5"), 0.5)
eq(tonumber("-3"), -3)
eq(tonumber("abc"), nil)
eq(tonumber(""), nil)
eq(tonumber("1 2"), nil)
eq(tonumber("ff", 16), 255)
eq(tonumber("zz", 36), 1295)
eq(tonumber("777", 8), 511)
eq(tonumber("8", 8), nil)
eq(tonumber(5), 5)
eq(tonumber({}), nil)
eq(type(nil), "nil")
eq(type(print), "function")
eq(type({}), "table")
eq(type("s"), "string")
eq(type(2), "number")
eq(type(true), "boolean")
ok, err = pcall(type)
eq(err:find("bad argument #1 to 'type' %(value expected%)") ~= nil, true, err)
ok, err = pcall(setmetatable, 1, {})
eq(err:find("bad argument #1 to 'setmetatable' %(table expected, got number%)") ~= nil, true, err)

-- ipairs stops at the first nil; pairs visits everything
local arr = {1, 2, nil, 4}
local cnt = 0
for i, v in ipairs(arr) do
  cnt = cnt + 1
end
eq(cnt, 2)
local keys = 0
for k, v in pairs({a = 1, b = 2, 3, 4}) do
  keys = keys + 1
end
eq(keys, 4)
local proxied = setmetatable({}, {
  __index = function(t, i)
    if i <= 3 then
      return i * 10
    end
  end,
})
local sum = 0
for i, v in ipairs(proxied) do
  sum = sum + v
end
eq(sum, 60)
-- modifying existing fields during traversal is allowed
local mod = {a = 1, b = 2, c = 3}
for k in pairs(mod) do
  mod[k] = nil
end
eq(next == nil and "x" or "x", "x")
local left = 0
for _ in pairs(mod) do
  left = left + 1
end
eq(left, 0)

print("meta ok")
