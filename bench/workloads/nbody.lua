local seed = 42
local M = 2147483647
local function rnd()
  seed = seed * 16807 % M
  return seed / M
end
local bodies = {}
for i = 1, 50 do
  bodies[i] = { x = rnd() * 100, y = rnd() * 100, vx = 0.0, vy = 0.0, m = 0.5 + rnd() }
end
local n = #bodies
for step = 1, 200 do
  for i = 1, n do
    local a = bodies[i]
    for j = i + 1, n do
      local b = bodies[j]
      local dx = b.x - a.x
      local dy = b.y - a.y
      local d2 = dx * dx + dy * dy + 0.01
      local inv = 1 / (d2 * math.sqrt(d2))
      a.vx = a.vx + dx * b.m * inv
      a.vy = a.vy + dy * b.m * inv
      b.vx = b.vx - dx * a.m * inv
      b.vy = b.vy - dy * a.m * inv
    end
  end
  for i = 1, n do
    local a = bodies[i]
    a.x = a.x + a.vx * 0.01
    a.y = a.y + a.vy * 0.01
  end
end
local e = 0
for i = 1, n do
  local a = bodies[i]
  e = e + a.vx * a.vx + a.vy * a.vy
end
print(string.format("%.4f", e))
