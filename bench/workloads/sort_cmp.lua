local seed = 7
local M = 2147483647
local a = {}
for i = 1, 3000 do
  seed = seed * 16807 % M
  a[i] = seed
end
table.sort(a, function(x, y)
  return x > y
end)
print(a[1], a[#a])
