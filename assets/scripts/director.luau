--!strict
-- 웨이브 진행자: wait()로 시간을 두고 가장자리에서 적을 내보낸다 (Director 엔티티에 붙는다).
-- 웨이브마다 적이 늘고, 2웨이브부터 공전자가 섞인다. 남은 적이 없거나 시간이 지나면 다음 웨이브.

local Director = {}

local EDGE_X, EDGE_Y = 290, 160

-- 경기장 가장자리의 무작위 한 점 (엔진 시드 난수)
local function edge_point(): (number, number)
	if math.random() < 0.5 then
		return (if math.random() < 0.5 then -EDGE_X else EDGE_X), (math.random() * 2 - 1) * EDGE_Y
	end
	return (math.random() * 2 - 1) * EDGE_X, (if math.random() < 0.5 then -EDGE_Y else EDGE_Y)
end

local function playing(): boolean
	local player = world.find("Player")
	return player ~= nil and (player.Player :: Player).hp > 0
end

-- 충돌 레이어 (swarm `layers`와 같은 값): 적 = 2, 플레이어(1)·총알(4)과 닿는다
local ENEMY, PLAYER, BULLET = 2, 1, 4

local KINDS = {
	chaser = {
		sprite = { image = { path = "images/slime.png" }, size = { x = 14, y = 14 } },
		enemy = { hp = 1, speed = 38, value = 10 },
		radius = 7,
	},
	orbiter = {
		sprite = { color = { r = 0.55, g = 0.75, b = 1.0, a = 1 }, size = { x = 10, y = 10 } },
		enemy = { hp = 2, speed = 0, value = 25 },
		radius = 6,
	},
}

local function spawn(kind: string, x: number, y: number)
	local k = KINDS[kind]
	world.spawn({
		Name = kind,
		Transform = { translation = { x = x, y = y, z = 1 } },
		Sprite = k.sprite,
		Enemy = k.enemy,
		Collider = { shape = { Circle = { radius = k.radius } }, layers = ENEMY, mask = PLAYER + BULLET },
		Script = { source = { path = "scripts/" .. kind .. ".luau" } },
	})
end

function Director.on_start(self: Entity)
	wait(1)
	local wave = 0
	while playing() do
		wave += 1
		local w = self.Wave :: Wave
		w.number = wave
		log.info("웨이브", wave)
		for i = 1, 2 + wave * 2 do
			if not playing() then
				return
			end
			local x, y = edge_point()
			spawn(if wave >= 2 and i % 3 == 0 then "orbiter" else "chaser", x, y)
			wait(0.4)
		end
		-- 다음 웨이브: 적을 다 잡거나 6초가 지나면
		local waited = 0
		while #world.each("Enemy") > 0 and waited < 6 do
			wait(0.5)
			waited += 0.5
		end
		wait(1)
	end
end

return Director
