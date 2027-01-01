-- A priority queue with a few helpers.
local Queue = {}
Queue.__index = Queue

--[[ Create a queue.
     `compare` decides which of two values leaves first. ]]
function Queue.new(compare)
  local self = setmetatable({ items = {}, size = 0 }, Queue)
  self.compare = compare or function(a, b) return a < b end
  return self
end

function Queue:push(value)
  self.size = self.size + 1
  self.items[self.size] = value
  local child = self.size
  while child > 1 do
    local parent = math.floor(child / 2)
    if not self.compare(self.items[child], self.items[parent]) then
      break
    end
    self.items[child], self.items[parent] = self.items[parent], self.items[child]
    child = parent
  end
end

function Queue:pop()
  if self.size == 0 then return nil, "empty" end
  local top = self.items[1]
  self.items[1] = self.items[self.size]
  self.items[self.size] = nil
  self.size = self.size - 1
  local parent = 1
  repeat
    local smallest = parent
    for offset = 0, 1 do
      local child = parent * 2 + offset
      if child <= self.size and self.compare(self.items[child], self.items[smallest]) then
        smallest = child
      end
    end
    local done = smallest == parent
    if not done then
      self.items[parent], self.items[smallest] = self.items[smallest], self.items[parent]
      parent = smallest
    end
  until done
  return top
end

local function map(list, fn, ...)
  local result = {}
  for index, value in ipairs(list) do
    result[#result + 1] = fn(value, index, ...)
  end
  return result
end

local jobs = {
  { name = "compile", cost = 12.5, tags = { "cpu", "slow" } },
  { name = 'upload', cost = 0x1F, tags = { "net" } },
  ["clean up"] = { name = [[sweep "old" files]], cost = 3e-1 },
}

local queue = Queue.new(function(a, b)
  return a.cost < b.cost or (a.cost == b.cost and a.name > b.name)
end)

for key, job in pairs(jobs) do
  if type(key) == "number" and key ~= 0 then
    queue:push(job)
  elseif key == "clean up" then
    job.cost = job.cost * 2 ^ 3 - -1 % 4
    queue:push(job)
  else
    error("unknown job: " .. tostring(key))
  end
end

while queue.size > 0 do
  local job = queue:pop()
  local tags = table.concat(map(job.tags or {}, string.upper), ", ")
  print(string.format("%-10s %6.2f\t[%s]\n", job.name, job.cost, tags))
end
