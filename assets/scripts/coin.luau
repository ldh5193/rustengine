--!strict
-- 동전: 제자리에서 흔들리며 숨 쉬듯 커졌다 작아진다.
-- M5 Luau 데모 — 게임을 켠 채로 이 파일을 고쳐 저장하면 다음 프레임부터 새 코드가 돈다 (엔티티별 상태는 유지).

local Coin = {}

function Coin.on_start(self: Entity)
	-- 동전마다 박자를 다르게: 컴포넌트가 아닌 이름(self.phase)은 엔티티별 스크립트 상태
	local transform = self.Transform :: Transform
	self.phase = transform.translation.x * 0.05
end

function Coin.on_update(self: Entity, dt: number)
	local t = time.elapsed() * 3 + self.phase
	local transform = self.Transform :: Transform

	local pulse = 1 + 0.12 * math.sin(t)
	transform.scale.x = pulse
	transform.scale.y = pulse

	-- z축 회전 쿼터니언: (0, 0, sin(a/2), cos(a/2))
	local angle = math.sin(t * 0.5) * 0.3
	transform.rotation.z = math.sin(angle / 2)
	transform.rotation.w = math.cos(angle / 2)
end

return Coin
