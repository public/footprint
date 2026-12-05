import os
from dataclasses import dataclass


@dataclass
class User:
    home: str = os.getcwd()
