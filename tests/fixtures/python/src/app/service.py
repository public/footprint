import requests

from app import User
from app.missing import Gone
from . import models
from .util.helpers import h


def run():
    return h(User(), models, requests, Gone)
