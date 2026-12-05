local Vec = {}
Vec.__index = Vec
function Vec.new(x, y)
  return setmetatable({ x = x, y = y }, Vec)
end
function Vec:add(o)
  return Vec.new(self.x + o.x, self.y + o.y)
end
function Vec:len2()
  return self.x * self.x + self.y * self.y
end
local acc = Vec.new(0, 0)
local d = Vec.new(1, 2)
local total = 0
for i = 1, 1000000 do
  acc = acc:add(d)
  total = total + acc:len2() % 3
end
print(acc.x, acc.y, total)
