-- 엔진 프렐류드: 비헤이비어 층 (설계 §4.9 ①). 엔진이 시작할 때 한 번 실행한다.
--
-- 스크립트가 보는 것:
--   self.Transform.translation.x = 3     -- 컴포넌트 읽기·쓰기 (Rust 컴포넌트 그대로, 리플렉션 경유)
--   self.timer = 0                       -- 컴포넌트가 아닌 이름은 엔티티별 스크립트 상태
--   world.find("Player"), world.spawn({...}), world.each("Coin")
--   input.axis("left", "right"), time.elapsed(), log.info(...)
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

local function forget(id: number)
	local p = proxies[id]
	if p ~= nil then
		info[p] = nil
		proxies[id] = nil
	end
end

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

print = function(...)
	api.log("info", text(...))
end

return { proxy = proxy, flush = flush, discard = discard, forget = forget }
