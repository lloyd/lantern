local kept = {}
local sum, fsum = 0, 0.0
for i = 1, 1000000 do
  local t = {i, i + 1, name = "e", w = i * 0.5}
  sum = sum + t[2]
  fsum = fsum + t.w
  if i % 1000 == 0 then
    kept[#kept + 1] = t
  end
end
print(fsum + sum, #kept)
