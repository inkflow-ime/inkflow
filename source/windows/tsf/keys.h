#pragma once
#include <windows.h>
#include "input.h"


inline bool textKey(WPARAM vk) {
    return vk == VK_BACK || vk == VK_DELETE || vk == VK_SPACE || vk == VK_RETURN ||
        (vk >= '0' && vk <= '9') || (vk >= 'A' && vk <= 'Z') ||
        (vk >= VK_NUMPAD0 && vk <= VK_DIVIDE) || (vk >= VK_OEM_1 && vk <= VK_OEM_3) ||
        (vk >= VK_OEM_4 && vk <= VK_OEM_8) || vk == VK_OEM_102;
}
