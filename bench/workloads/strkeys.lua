local t = {}
for i = 1, 2000 do
  t["k" .. i] = i
end
local sum = 0
for pass = 1, 50 do
  for i = 1, 2000 do
    sum = sum + t["k" .. i]
  end
end
print(sum)
