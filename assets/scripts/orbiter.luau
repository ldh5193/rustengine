--!strict
-- 공전자: 플레이어 둘레를 돌면서 반지름을 줄여 온다. 맞히기 까다로운 적.

local Orbiter = {}

function Orbiter.on_start(self: Entity)
	local player = world.find("Player")
	local me = (self.Transform :: Transform).translation
	local px, py = 0, 0
	if player ~= nil then
		local p = (player.Transform :: Transform).translation
		px, py = p.x, p.y
	end
	self.angle = math.atan2(me.y - py, me.x - px)
	self.radius = math.sqrt((me.x - px) ^ 2 + (me.y - py) ^ 2)
	-- 도는 방향은 무작위 (엔진 시드 난수 — 재생하면 같은 방향)
	self.spin = if math.random() < 0.5 then -1.4 else 1.4
end

function Orbiter.on_update(self: Entity, dt: number)
	local player = world.find("Player")
	if player == nil then
		return
	end
	local center = (player.Transform :: Transform).translation
	self.angle += self.spin * dt
	self.radius = math.max(26, self.radius - 14 * dt)
	local t = (self.Transform :: Transform).translation
	t.x = center.x + math.cos(self.angle) * self.radius
	t.y = center.y + math.sin(self.angle) * self.radius
end

return Orbiter
