import numpy as np
import pytest
from calibrate import FREQ, RATE, corrections


def test_room_cuts_only():
    t = np.arange(4*RATE)/RATE
    x = sum((.05 if f==160 else .01)*np.sin(2*np.pi*f*t) for f in FREQ)
    x[:RATE] = 0
    assert corrections(x).tolist() == [0,-4,0,0,0,0]
    with pytest.raises(ValueError):
        corrections(np.zeros_like(x))
