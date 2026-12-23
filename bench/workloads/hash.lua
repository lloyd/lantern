local t = {}
for i = 1, 200000 do
  t[i * 7919] = i
end
local sum = 0
for pass = 1, 5 do
  for k, v in pairs(t) do
    sum = sum + v
  end
end
local hits = 0
for i = 1, 200000, 3 do
  if t[i * 7919] then
    hits = hits + 1
  end
end
print(sum, hits)
