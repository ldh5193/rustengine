-- 엔진 프렐류드: 비헤이비어 층 (설계 §4.9 ①). 엔진이 시작할 때 한 번 실행한다.
--
-- 스크립트가 보는 것:
--   self.Transform.translation.x = 3     -- 컴포넌트 읽기·쓰기 (Rust 컴포넌트 그대로, 리플렉션 경유)
--   self.timer = 0                       -- 컴포넌트가 아닌 이름은 엔티티별 스크립트 상태
--   world.find("Player"), world.spawn({...}), world.each("Coin")
--   input.axis("left", "right"), time.elapsed(), log.info(...)
--   wait(1.5) (on_start·task.spawn 안), task.spawn(function() ... end)
--
-- 동작: 컴포넌트를 처음 읽으면 Rust에서 테이블로 받아 이번 호출 동안 캐시하고, 호출이 끝나면(flush)
-- 캐시한 컴포넌트를 모두 Rust에 다시 쓴다. 그래서 `self.Transform.scale.x = 2`처럼 중첩 필드를 고쳐도 반영된다.
-- `api`는 Rust가 프레임마다 채우는 함수 표 (스크립트에서는 보이지 않는다).

local api = ...

local info = setmetatable({}, { __mode = "k" }) -- proxy -> { id, cache }
local proxies = {} -- id -> proxy (엔티티별 상태가 프레임을 넘어 유지된다)
local touched = {} -- 이번 호출에서 컴포넌트를 읽거나 쓴 proxy

local Entity = {}

--- 컴포넌트를 가졌는지.
function Entity.has(self, component: string): boolean
	return api.has(info[self].id, component)
end

--- 엔티티를 지운다 (자식 포함).
function Entity.despawn(self)
	api.despawn(info[self].id)
end

local meta = {}

function meta.__index(proxy, key)
	local method = Entity[key]
	if method ~= nil then
		return method
	end
	local i = info[proxy]
	if key == "id" then
		return api.id_string(i.id)
	end
	local cached = i.cache[key]
	if cached ~= nil then
		return cached
	end
	local value = api.get(i.id, key)
	if value ~= nil then
		i.cache[key] = value
		touched[proxy] = true
	end
	return value
end

function meta.__newindex(proxy, key, value)
	if api.is_component(key) then
		info[proxy].cache[key] = value
		touched[proxy] = true
	else
		rawset(proxy, key, value)
	end
end

function meta.__tostring(proxy)
	return "Entity(" .. api.id_string(info[proxy].id) .. ")"
end

local function proxy(id: number)
	local p = proxies[id]
	if p == nil then
		p = setmetatable({}, meta)
		info[p] = { id = id, cache = {} }
		proxies[id] = p
	end
	return p
end

local function flush()
	for p in touched do
		local i = info[p]
		for key, value in i.cache do
			api.set(i.id, key, value)
		end
		table.clear(i.cache)
	end
	table.clear(touched)
end

local function discard()
	for p in touched do
		table.clear(info[p].cache)
	end
	table.clear(touched)
end

-- 코루틴 작업 (wait): 엔티티 ID -> { { co, wake } ... }. on_start와 task.spawn이 코루틴으로 돈다.
local tasks = {}
local current = nil -- 지금 실행 중인 엔티티 ID (task.spawn이 어느 엔티티에 붙일지)

local function queue(id: number, t)
	local list = tasks[id]
	if list == nil then
		list = {}
		tasks[id] = list
	end
	table.insert(list, t)
end

--- 코루틴을 이어서 실행한다. 아직 안 끝났으면 작업 목록에 넣는다. 오류면 오류 값을 돌려준다 (던지지 않음).
local function resume(id: number, co: thread, ...): any
	local ok, result = coroutine.resume(co, ...)
	if not ok then
		return result
	end
	if coroutine.status(co) ~= "dead" then
		queue(id, { co = co, wake = api.elapsed() + (tonumber(result) or 0) })
	end
	return nil
end

--- `current`를 `id`로 두고 `fn`을 부른다. 오류가 나도 `current`를 되돌린 뒤 다시 던진다.
local function within(id: number, fn, ...)
	local previous = current
	current = id
	local ok, failure = pcall(fn, ...)
	current = previous
	if not ok then
		error(failure, 0)
	end
end

local function start_now(id: number, fn, ...)
	local failure = resume(id, coroutine.create(fn), ...)
	if failure ~= nil then
		error(failure, 0)
	end
end

--- Rust가 on_start·콜백(on_collision_start 등) 대신 부른다: 코루틴으로 실행해 그 안에서 wait()를 쓸 수 있게.
local function start(id: number, fn, self, ...)
	within(id, start_now, id, fn, self, ...)
end

--- Rust가 매 프레임 on_update 전에 부른다: 깨어날 시간이 된 작업을 이어서 실행.
local function tick(id: number)
	local list = tasks[id]
	if list == nil then
		return
	end
	local now = api.elapsed()
	tasks[id] = nil
	local previous = current
	current = id
	-- 한 작업이 오류를 내도 나머지 작업은 버리지 않는다 (다시 목록에 넣고, 고쳐 저장하면 이어서 돈다)
	local failure = nil
	for _, t in list do
		if failure == nil and now >= t.wake then
			failure = resume(id, t.co)
		else
			queue(id, t)
		end
	end
	current = previous
	if failure ~= nil then
		error(failure, 0)
	end
end

local function forget(id: number)
	local p = proxies[id]
	if p ~= nil then
		info[p] = nil
		proxies[id] = nil
	end
	tasks[id] = nil
end

--- Luau가 붙잡고 있는 엔티티 ID 전부 (객체·작업). Rust가 매 프레임 지워진 것을 골라 forget한다.
local function ids(): { number }
	local list = {}
	for id in proxies do
		table.insert(list, id)
	end
	for id in tasks do
		if proxies[id] == nil then
			table.insert(list, id)
		end
	end
	return list
end

--- 게임 시간으로 `seconds`초 기다린다 (일시정지 중에는 흐르지 않음). on_start·task.spawn 안에서만.
function wait(seconds: number?)
	if not coroutine.isyieldable() then
		error("wait()는 on_start나 task.spawn 함수 안에서만 쓸 수 있습니다 (on_update는 매 프레임 끝까지 실행)", 2)
	end
	coroutine.yield(seconds or 0)
end

task = {
	--- 함수를 코루틴으로 바로 실행한다 (안에서 wait 가능). 지금 스크립트의 엔티티에 붙고, 엔티티가 지워지면 같이 끝난다.
	spawn = function(fn, ...)
		if current == nil then
			error("task.spawn은 스크립트 콜백 안에서만 쓸 수 있습니다", 2)
		end
		local failure = resume(current, coroutine.create(fn), ...)
		if failure ~= nil then
			error(failure, 0)
		end
	end,
	wait = wait,
}

local function text(...)
	local parts = table.pack(...)
	for n = 1, parts.n do
		parts[n] = tostring(parts[n])
	end
	return table.concat(parts, " ", 1, parts.n)
end

world = {
	--- 이름·씬 키·ID("3v0")로 찾는다. 없으면 nil.
	find = function(name: string)
		local id = api.find(name)
		return if id ~= nil then proxy(id) else nil
	end,
	--- 컴포넌트 표로 엔티티를 만든다: world.spawn({ Name = "Bullet", Transform = { translation = { x = 1 } } })
	spawn = function(components)
		return proxy(api.spawn(components))
	end,
	--- 컴포넌트를 가진 엔티티 목록.
	each = function(component: string)
		local list = {}
		for n, id in api.each(component) do
			list[n] = proxy(id)
		end
		return list
	end,
}

input = {
	pressed = function(action: string): boolean
		return api.pressed(action)
	end,
	just_pressed = function(action: string): boolean
		return api.just_pressed(action)
	end,
	axis = function(negative: string, positive: string): number
		return api.axis(negative, positive)
	end,
}

time = {
	elapsed = function(): number
		return api.elapsed()
	end,
	frame = function(): number
		return api.frame()
	end,
}

log = {
	info = function(...)
		api.log("info", text(...))
	end,
	warn = function(...)
		api.log("warn", text(...))
	end,
	error = function(...)
		api.log("error", text(...))
	end,
}

-- math.random은 엔진 시드의 난수로 바꾼다 (Luau 기본은 실행마다 달라 재생·동등성 검사가 깨진다).
-- 모양은 Lua와 같다: random() → [0, 1), random(n) → 1..n 정수, random(m, n) → m..n 정수
math.random = function(m: number?, n: number?): number
	local r = api.random()
	if m == nil then
		return r
	end
	local low, high = if n == nil then 1 else m, if n == nil then m else n
	return low + math.floor(r * (high - low + 1))
end

print = function(...)
	api.log("info", text(...))
end

--- 확장 함수(`physics.raycast` 등)의 Luau 쪽 껍데기: 엔티티 객체 인자를 { __entity = id }로 바꿔 Rust에 넘긴다.
local function make_ext(name: string)
	return function(...)
		local args = table.pack(...)
		for n = 1, args.n do
			local i = info[args[n]]
			if i ~= nil then
				args[n] = { __entity = i.id }
			end
		end
		return api.ext(name, table.unpack(args, 1, args.n))
	end
end

--- Rust가 on_update를 부를 때 (task.spawn이 엔티티를 알 수 있게).
local function update(id: number, fn, self, dt: number)
	within(id, fn, self, dt)
end

return {
	proxy = proxy,
	flush = flush,
	discard = discard,
	forget = forget,
	ids = ids,
	start = start,
	tick = tick,
	update = update,
	make_ext = make_ext,
}
