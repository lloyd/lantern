local n = 2000000
local p = {}
for i = 1, n do
  p[i] = true
end
p[1] = false
local i = 2
while i * i <= n do
  if p[i] then
    local j = i * i
    while j <= n do
      p[j] = false
      j = j + i
    end
  end
  i = i + 1
end
local c = 0
for k = 1, n do
  if p[k] then
    c = c + 1
  end
end
print(c)
