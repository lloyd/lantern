-- 64-bit integers: range, wraparound, conversions, comparisons and keys.
local function eq(a, b, msg)
  if a ~= b then
    error((msg or "eq") .. ": expected " .. tostring(b) .. ", got " .. tostring(a), 2)
  end
end

local max, min = math.maxinteger, math.mininteger
eq(tostring(max), "9223372036854775807")
eq(tostring(min), "-9223372036854775808")
eq(max, 9223372036854775807)
eq(min, -9223372036854775807 - 1)

-- wraparound at 64 bits, not 48
eq(max + 1, min)
eq(min - 1, max)
eq(-min, min)
eq(max * 2, -2)
eq(min * -1, min)
local p47 = 140737488355328
eq(p47 - 1 + 1, p47)
eq(tostring(p47), "140737488355328")
eq(tostring(-p47 - 1), "-140737488355329")
eq(p47 * p47, 0)
eq(p47 * 65536, min)
eq(tostring(1000000007 * 1000000009), "1000000016000000063")

-- big integers are ordinary numbers
local id = 1234567890123456789
eq(type(id), "number")
eq(id + 1 - 1, id)
eq(id % 1000, 789)
eq(-id % 1000, 211)
eq(min % -1, 0)
eq(id / 1, 1.2345678901234568e18)
eq(id == 1234567890123456789, true)
eq(id ~= 1234567890123456788, true)
eq(id < 1234567890123456790, true)
eq(id <= id, true)
eq(id > p47, true)
eq(-id < -p47, true)
eq(math.abs(-id), id)
eq(math.abs(min), min)
eq(math.max(1, id, 3), id)
eq(math.min(1, -id, 3), -id)
eq(math.floor(id), id)
eq(math.ceil(-id), -id)

-- exact integer/float comparisons beyond 2^53
local f53 = 2.0 ^ 53
local i53 = 9007199254740992
eq(i53 == f53, true)
eq(i53 + 1 == f53, false)
eq(i53 + 1 > f53, true)
eq(i53 + 1 < f53 + 2, true)
eq(f53 < i53 + 1, true)
eq(max < 2.0 ^ 63, true)
eq(max == 2.0 ^ 63, false)
eq(min == -(2.0 ^ 63), true)
eq(min <= -(2.0 ^ 63), true)
eq(max < 0 / 0, false)
eq(math.floor(2.0 ^ 62), 4611686018427387904)
eq(math.floor(2.0 ^ 63), 2.0 ^ 63)
eq(math.floor(-(2.0 ^ 63)), min)

-- literals and tonumber
eq(9223372036854775807, max)
eq(9223372036854775808, 2.0 ^ 63)
eq(0x7fffffffffffffff, max)
eq(0xffffffffffffffff, -1)
eq(tonumber("9223372036854775807"), max)
eq(tonumber("-9223372036854775808"), min)
eq(tonumber("  1234567890123456789  "), id)
eq(tonumber("7fffffffffffffff", 16), max)
eq(tonumber("-zz", 36), -1295)
eq(tonumber("1" .. string.rep("0", 15)), 1000000000000000)

-- formatting
eq(string.format("%d", max), "9223372036854775807")
eq(string.format("%d", min), "-9223372036854775808")
eq(string.format("%5d|%-22d|", 7, id), "    7|1234567890123456789   |")
eq(string.format("%x", max), "7fffffffffffffff")
eq(string.format("%X", id), "112210F47DE98115")
eq(string.format("%d", 2.0 ^ 53), "9007199254740992")
eq(string.format("%q", min), "0x8000000000000000")
eq(string.format("%q", id), "1234567890123456789")
eq(string.format("%s", id), "1234567890123456789")
eq("id=" .. id, "id=1234567890123456789")
eq(table.concat({id, max}, ","), "1234567890123456789,9223372036854775807")
eq(
  select(2, pcall(string.format, "%d", 2.0 ^ 63)),
  "bad argument #2 to 'string.format' (number has no integer representation)"
)

-- table keys: big integers and their float twins are the same key
local t = {}
t[id] = "a"
t[2.0 ^ 60] = "b"
t[max] = "c"
eq(t[1234567890123456789], "a")
eq(t[1152921504606846976], "b")
eq(t[2 ^ 60], "b")
eq(t[max], "c")
eq(t[max - 1], nil)
eq(t[2.0 ^ 59], nil)
eq(rawget(t, 2.0 ^ 60), "b")
local n = 0
for k, v in pairs(t) do
  n = n + 1
  eq(math.type and math.type(k) or "integer", "integer")
end
eq(n, 3)
local order = {}
local u = {[max] = 1, [p47] = 2, [-id] = 3, [5] = 4, [id] = 5}
for k in pairs(u) do
  order[#order + 1] = k
end
eq(#order, 5)
local keys = {}
for _, k in ipairs(order) do
  keys[k] = true
end
eq(keys[max] and keys[p47] and keys[-id] and keys[5] and keys[id], true)

-- numeric for loops at the edges of the range
local count = 0
for i = max - 2, max do
  count = count + 1
end
eq(count, 3)
count = 0
for i = min, min + 2 do
  count = count + 1
end
eq(count, 3)
count = 0
for i = min + 1, min, -1 do
  count = count + 1
end
eq(count, 2)
count = 0
for i = max - 10, max, 5 do
  count = count + 1
end
eq(count, 3)
count = 0
for i = 1, 2.0 ^ 70 do
  count = count + 1
  if count == 5 then
    break
  end
end
eq(count, 5)
count = 0
for i = 1, -(2.0 ^ 70) do
  count = count + 1
end
eq(count, 0)
local last
for i = p47 - 2, p47 + 2 do
  last = i
end
eq(last, p47 + 2)

-- sorting and random stay exact
local arr = {id, 3, max, -id, min, p47}
table.sort(arr)
eq(arr[1], min)
eq(arr[2], -id)
eq(arr[3], 3)
eq(arr[4], p47)
eq(arr[5], id)
eq(arr[6], max)
local r = math.random(max - 10, max)
eq(r >= max - 10 and r <= max, true)
r = math.random(min, max)
eq(math.type and math.type(r) or "integer", "integer")

print("integers ok")
