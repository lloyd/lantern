local gen = coroutine.wrap(function()
  local i = 0
  while true do
    i = i + 1
    coroutine.yield(i)
  end
end)
local sum = 0
for i = 1, 300000 do
  sum = sum + gen()
end
print(sum)
