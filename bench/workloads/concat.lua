-- Adapter-style string building: variadic helpers and table.concat.
local function row(sep, ...)
  local parts = {...}
  for i = 1, select('#', ...) do
    parts[i] = tostring(parts[i])
  end
  return table.concat(parts, sep)
end
local function log(acc, fmt, ...)
  acc[#acc + 1] = string.format(fmt, ...)
end
local lines, out = {}, {}
for i = 1, 100000 do
  lines[#lines + 1] = row(",", i, i * 2, "id" .. i % 97, i % 3 == 0)
  if i % 10 == 0 then
    log(out, "%d:%s", i, lines[#lines])
  end
end
local doc = table.concat(lines, "\n")
print(#doc, #table.concat(out), select('#', table.unpack(lines, 1, 200)))
