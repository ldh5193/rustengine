--!strict
-- 추격자: 플레이어 쪽으로 다가오며 진행 방향에 수직으로 살짝 흔든다.
-- M6에서 Rust로 승격됨 (swarm의 ChaserBrain·chaser_brain) — 게임은 이 파일 대신 Rust 버전을 돌린다.
-- 이 파일은 동등성 검사(port_difftest)의 기준으로 남겨 둔다: Rust 버전을 고치면 이 파일과 비교해 같은지 확인.

local Chaser = {}

function Chaser.on_start(self: Entity)
	-- 위상은 위치에서 정한다. math.random을 쓰면 Rust로 옮겼을 때 난수를 꺼내는 순서가 달라져 결과가 어긋난다.
	self.wobble = (self.Transform :: Transform).translation.x * 0.1
end

function Chaser.on_update(self: Entity, dt: number)
	local player = world.find("Player")
	if player == nil then
		return
	end
	local me = self.Transform :: Transform
	local target = (player.Transform :: Transform).translation
	local dx = target.x - me.translation.x
	local dy = target.y - me.translation.y
	local len = math.sqrt(dx * dx + dy * dy)
	if len < 1 then
		return
	end
	local speed = (self.Enemy :: Enemy).speed
	self.wobble += dt * 4
	local side = math.sin(self.wobble) * 0.3
	local nx, ny = dx / len, dy / len
	me.translation.x += (nx - ny * side) * speed * dt
	me.translation.y += (ny + nx * side) * speed * dt
end

return Chaser
