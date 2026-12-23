local total, finds = 0, 0
for i = 1, 200000 do
  local s = string.format("%d:%s", i, tostring(3 * i))
  total = total + #s
  if string.find(s, "77", 1, true) then
    finds = finds + 1
  end
end
local text = string.rep("abc123 ", 20000)
local words = 0
for w in string.gmatch(text, "%a+") do
  words = words + 1
end
local r, n = string.gsub(text, "%d", "x")
print(total, finds, words, n, #r, string.upper(string.sub(r, 1, 6)))
