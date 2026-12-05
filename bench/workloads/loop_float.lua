local x, y = 0.5, 0.25
for i = 1, 10000000 do
  x = x * 0.999999 + y
  y = y * 0.5 + 0.1
end
print(string.format("%.6f %.6f", x, y))
