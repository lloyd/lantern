local seed = 7
local M = 2147483647
local a = {}
for i = 1, 200000 do
  seed = seed * 16807 % M
  a[i] = seed
end
table.sort(a)
local ok = 1
for i = 2, #a do
  if a[i - 1] > a[i] then
    ok = 0
  end
end
print(a[1], a[#a], ok)
