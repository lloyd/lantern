-- lantern-only: behaviour that is the dialect's contract and differs from Lua 5.4.
local function eq(a, b, msg)
  if a ~= b then error((msg or "eq") .. ": expected " .. tostring(b) .. ", got " .. tostring(a), 2) end
end

-- integers are 48-bit and wrap
local max = 140737488355327
eq(max + 1, -140737488355328)
eq(-max - 1 - 1, max)
eq(max * 2, -2)
eq(math.abs(-max - 1), -max - 1)
eq(0x7fffffffffff, max)
eq(0xffffffffffff, -1)
eq(tostring(2 ^ 53), "9007199254740992.0")

-- floats print every digit and never use an exponent
eq(tostring(1e20), "100000000000000000000.0")
eq(tostring(0.1), "0.1")
eq(tostring(1e-5), "0.00001")
eq(tostring(0 / 0), "NaN")
eq(tostring(1 / 0), "inf")
eq(tostring(100 / 2), "50.0")

-- no string <-> number coercion
local ok, err = pcall(function() return "10" + 1 end)
eq(ok, false)
ok, err = pcall(function() return ("5"):rep("2") end)
eq(ok, false)
eq("1" == 1, false)

-- the sandbox surface: these are absent
local absent = { select, next, unpack, rawlen, xpcall, load, loadstring, dofile, require,
  collectgarbage, io, os, debug, utf8, package, _G, _VERSION }
eq(#absent, 0)
eq(table.concat, nil)
eq(table.unpack, nil)
eq(math.tointeger, nil)
eq(math.type, nil)
eq(coroutine.close, nil)
eq(string.pack, nil)

-- library members iterate in registration order
local names = {}
for k in pairs(table) do names[#names + 1] = k end
eq(names[1] .. names[2] .. names[3], "insertremovesort")

-- pairs order is insertion order for new keys, deterministic across runs
local t = {}
t.zeta = 1; t.alpha = 2; t.mid = 3
local order = ""
for k in pairs(t) do order = order .. k .. " " end
eq(order, "zeta alpha mid ")

-- random streams are reproducible
math.randomseed(42)
local a1, a2 = math.random(1000), math.random()
math.randomseed(42)
eq(math.random(1000), a1)
eq(math.random(), a2)

-- natives display with their ordinal
eq(tostring(print):match("^function: native#%d+$") ~= nil, true)

print("dialect ok")
