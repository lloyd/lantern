local function make(start)
  local c = start
  return function(n)
    c = c + n
    return c
  end
end
local sum = 0
for i = 1, 500000 do
  local f = make(i)
  sum = sum + f(1) + f(2)
end
print(sum)
